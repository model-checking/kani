// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
use crate::codegen_cprover_gotoc::{
    GotocCtx,
    codegen::{ty_stable::pointee_type_stable, typ},
};
use crate::kani_middle::attributes::KaniAttributes;
use cbmc::goto_program::FunctionContract;
use cbmc::goto_program::{Expr, Lambda, Location};
use kani_metadata::AssignsContract;
use rustc_public::CrateDef;
use rustc_public::mir::mono::Instance;
use rustc_public::mir::{Local, VarDebugInfoContents};
use rustc_public::ty::{FnDef, RigidTy, TyKind};

impl GotocCtx<'_, '_> {
    /// Given the instance of the `proof_for_contract` target whose contract the harness checks
    /// (see `check_contract_instance`), find or create the `AssignsContract` that needs to be
    /// enforced and attach it to the symbol for which it needs to be enforced.
    ///
    /// 1. Gets the `#[kanitool::modifies_wrapper = "..."]` closure of the instance.
    /// 2. The additional arguments for the inner checks are locations that may be modified.
    ///    Add them to the list of CBMC's assigns.
    /// 3. Returns the mangled name of the symbol it attached the contract to.
    ///
    /// The contract instrumentation no longer has a recursion tracker static to exclude from
    /// `--nondet-static`: the state of the contract check is verifier-internal (see
    /// `kani::internal::contract_check_mode`), so `recursion_tracker` is always `None`.
    pub fn handle_check_contract(&mut self, checked_instance: Instance) -> Option<AssignsContract> {
        let (check_instance, modify) =
            self.find_contract_closures(checked_instance).unwrap_or_else(|| {
                panic!("no modifies wrapper for the checked instance `{}`", checked_instance.name())
            });
        self.attach_modifies_contract(check_instance, modify).map(|()| AssignsContract {
            recursion_tracker: None,
            contracted_function_name: modify.mangled_name(),
        })
    }

    /// Find the check closure and its modifies wrapper for the function under contract
    /// verification. I.e.: check -> modifies.
    fn find_contract_closures(&mut self, instance: Instance) -> Option<(Instance, Instance)> {
        let contract_attrs =
            KaniAttributes::for_instance(self.tcx, instance).contract_attributes()?;
        let mut find_closure = |inside: Instance, name: &str| {
            let body = self.transformer.body_ref(self.tcx, inside);
            body.var_debug_info.iter().find_map(|var_info| {
                if var_info.name.as_str() == name {
                    let ty = match &var_info.value {
                        VarDebugInfoContents::Place(place) => place.ty(body.locals()).unwrap(),
                        VarDebugInfoContents::Const(const_op) => const_op.ty(),
                    };
                    if let TyKind::RigidTy(RigidTy::Closure(def, args)) = ty.kind() {
                        return Some(Instance::resolve(FnDef(def.def_id()), &args).unwrap());
                    }
                }
                None
            })
        };
        let check_instance = find_closure(instance, contract_attrs.checked_with.as_str())?;
        let modify_instance =
            find_closure(check_instance, contract_attrs.modifies_wrapper.as_str())?;
        Some((check_instance, modify_instance))
    }

    /// Convert the Kani level contract into a CBMC level contract by creating a
    /// CBMC lambda.
    fn codegen_modifies_contract(
        &mut self,
        goto_annotated_fn_name: &str,
        modifies: Instance,
        loc: Location,
    ) -> (FunctionContract, bool, bool) {
        let goto_annotated_fn_typ = self
            .symbol_table
            .lookup(goto_annotated_fn_name)
            .unwrap_or_else(|| panic!("Function '{goto_annotated_fn_name}' is not declared"))
            .typ
            .clone();

        // Find the statics Kani's instrumentation writes: the memory-initialization state
        // (`KaniMemoryInitializationState`) and the state of the validity checks
        // (`KaniUntypedWriteState`). They are tagged with `fn_marker`s (a
        // `#[rustc_diagnostic_item]` can no longer be applied to statics). Their goto symbols are
        // named after the statics' mangled names, matching `codegen_static`.
        let shadow_memory_assign = {
            let mut crates = rustc_public::find_crates("kani");
            if crates.is_empty() {
                // In case we are using `kani_core`.
                crates.extend(rustc_public::find_crates("core"));
            }
            crates
                .into_iter()
                .flat_map(|krate| krate.statics())
                .filter(|static_def| {
                    matches!(
                        crate::kani_middle::attributes::fn_marker(*static_def).as_deref(),
                        Some("KaniMemoryInitializationState" | "KaniUntypedWriteState")
                    )
                })
                .map(|static_def| Instance::from(static_def).mangled_name())
                .filter_map(|shadow_memory_table| {
                    self.symbol_table.lookup(&shadow_memory_table).cloned()
                })
                .map(|shadow_memory_symbol| {
                    Lambda::as_contract_for(
                        &goto_annotated_fn_typ,
                        None,
                        shadow_memory_symbol.to_expr(),
                    )
                })
                .collect::<Vec<_>>()
        };

        // The last argument is a tuple with addresses that can be modified.
        let modifies_local = Local::from(modifies.fn_abi().unwrap().args.len());
        let modifies_ty = self.local_ty_stable(modifies_local);
        let modifies_args =
            self.codegen_place_stable(&modifies_local.into(), loc).unwrap().goto_expr;
        let TyKind::RigidTy(RigidTy::Tuple(modifies_tys)) = modifies_ty.kind() else {
            unreachable!("found {:?}", modifies_ty.kind())
        };

        let has_modifies_targets = !modifies_tys.is_empty();
        for ty in &modifies_tys {
            assert!(ty.kind().is_any_ptr(), "Expected pointer, but found {ty}");
        }

        let assigns: Vec<_> = modifies_tys
            .into_iter()
            .enumerate()
            // do not attempt to dereference (and assign) a ZST
            .filter(|(_, ty)| !self.is_zst_stable(pointee_type_stable(*ty).unwrap()))
            .map(|(idx, ty)| {
                let ptr = modifies_args.clone().member(idx.to_string(), &self.symbol_table);
                if self.is_fat_pointer_stable(ty) {
                    let unref = match ty.kind() {
                        TyKind::RigidTy(RigidTy::RawPtr(pointee_ty, _)) => pointee_ty,
                        kind => unreachable!("Expected a raw pointer, but found {:?}", kind),
                    };
                    // The pointee spans `len` elements for slices and `str`, and the size the
                    // vtable records for trait objects.
                    let len = || ptr.clone().member("len", &self.symbol_table);
                    let size = match unref.kind() {
                        TyKind::RigidTy(RigidTy::Slice(elt_type)) => {
                            let elt_size = elt_type.layout().unwrap().shape().size.bytes();
                            len().mul(Expr::size_constant(
                                elt_size.try_into().unwrap(),
                                &self.symbol_table,
                            ))
                        }
                        TyKind::RigidTy(RigidTy::Str) => len(),
                        TyKind::RigidTy(RigidTy::Dynamic(..)) => ptr
                            .clone()
                            .member("vtable", &self.symbol_table)
                            .dereference()
                            .member(typ::VTABLE_SIZE_FIELD, &self.symbol_table),
                        // For adt, see https://rust-lang.zulipchat.com/#narrow/stream/182449-t-compiler.2Fhelp
                        TyKind::RigidTy(RigidTy::Adt(..)) => {
                            todo!("Adt fat pointers not implemented")
                        }
                        kind => unreachable!("Generating a fat pointer to {:?}", kind),
                    };
                    Lambda::as_contract_for(
                        &goto_annotated_fn_typ,
                        None,
                        self.codegen_object_upto(ptr.member("data", &self.symbol_table), size),
                    )
                } else {
                    Lambda::as_contract_for(&goto_annotated_fn_typ, None, ptr.dereference())
                }
            })
            .chain(shadow_memory_assign.iter().cloned())
            .collect();

        (FunctionContract::new(assigns), has_modifies_targets, !shadow_memory_assign.is_empty())
    }

    /// Convert the contract to a CBMC contract, then attach it to `instance`.
    /// `instance` must have previously been declared.
    ///
    /// Returns `None` when the function has no `modifies` targets, no shadow-memory writes,
    /// and static interprocedural MIR analysis proves that all reachable writes stay within the
    /// checked function's own stack locals (allowing the driver to skip redundant DFCC
    /// write-set instrumentation).
    ///
    /// This merges with any previously attached contracts.
    pub fn attach_modifies_contract(
        &mut self,
        check_instance: Instance,
        instance: Instance,
    ) -> Option<()> {
        // This should be safe, since the contract is pretty much evaluated as
        // though it was the first (or last) assertion in the function.
        assert!(self.current_fn.is_none());
        let body = self.transformer.body(self.tcx, instance);
        self.set_current_fn(instance, &body);
        let mangled_name = instance.mangled_name();
        let (goto_contract, has_modifies_targets, has_shadow_memory) = self
            .codegen_modifies_contract(
                &mangled_name,
                instance,
                self.codegen_span_stable(instance.def.span()),
            );
        self.reset_current_fn();

        if !has_modifies_targets
            && !has_shadow_memory
            && self.is_empty_contract_frame_pure(check_instance, instance)
        {
            return None;
        }

        self.symbol_table.attach_contract(&mangled_name, goto_contract);
        Some(())
    }
}
