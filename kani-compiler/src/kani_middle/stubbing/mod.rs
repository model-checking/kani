// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
//! This module contains code for implementing stubbing.

mod annotations;

use itertools::Itertools;
use rustc_span::DUMMY_SP;
use std::collections::HashMap;
use tracing::{debug, trace};

use crate::kani_middle::attributes::KaniAttributes;
use kani_metadata::HarnessMetadata;
use rustc_hir::def_id::DefId;
use rustc_middle::mir::Const;
use rustc_middle::ty::{self, EarlyBinder, TyCtxt, TypeFoldable, TypingEnv};
use rustc_public::mir::ConstOperand;
use rustc_public::mir::mono::Instance;
use rustc_public::mir::visit::{Location, MirVisitor};
use rustc_public::rustc_internal;
use rustc_public::ty::{FnDef, GenericArgs, RigidTy, TyKind};
use rustc_public::{CrateDef, CrateItem};

use self::annotations::update_stub_mapping;

/// Collects the stubs from the harnesses in a crate.
pub fn harness_stub_map(
    tcx: TyCtxt,
    harness: Instance,
    metadata: &HarnessMetadata,
) -> HashMap<DefId, DefId> {
    let def_id = rustc_internal::internal(tcx, harness.def.def_id());
    let attrs = &metadata.attributes;
    let mut stub_pairs = HashMap::default();
    for stubs in &attrs.stubs {
        update_stub_mapping(tcx, def_id.expect_local(), stubs, &mut stub_pairs);
    }

    let attributes = KaniAttributes::for_item(tcx, def_id);
    let check_conflict = |target: FnDef, attribute: &str| {
        let target_id = rustc_internal::internal(tcx, target.def_id());
        if stub_pairs.contains_key(&target_id) {
            tcx.dcx().span_err(
                tcx.def_span(def_id),
                format!(
                    "function `{}` cannot be both the target of `#[kani::{attribute}]` and replaced by `#[kani::stub]`",
                    crate::kani_middle::strip_local_crate_prefix(target.name())
                ),
            );
        }
    };
    if let Some(target) = attributes.interpret_for_contract_attribute() {
        check_conflict(target, "proof_for_contract");
    }
    for target in attributes
        .interpret_stub_verified_attribute()
        .into_iter()
        .unique_by(|target| target.def_id())
    {
        check_conflict(target, "stub_verified");
    }
    stub_pairs
}

/// For the purpose of checking generic argument length, don't consider the `Self` generic argument.
/// The purpose is to allow stubbing out:
/// ```rust
/// pub trait Foo {
///    fn foo(&self) -> bool {
///        false
///    }
/// }
/// ```
/// with:
/// ```rust
/// pub fn stub_foo() -> bool {
///    true
/// }
/// ```
/// Since `rustc_public` APIs introduce a `Self` generic argument for trait functions
fn generic_args_len_without_self(args: &GenericArgs) -> usize {
    let len = args.0.len();
    if len == 0 {
        return len;
    }
    let has_self = args.0.iter().any(|arg| {
        if let Some(ty) = arg.ty()
            && let TyKind::Param(param_ty) = ty.kind()
        {
            param_ty.name == "Self"
        } else {
            false
        }
    });
    if has_self { len - 1 } else { len }
}

/// Checks whether the stub is compatible with the original function/method: do
/// the arities and types (of the parameters and return values) match up? This
/// does **NOT** check whether the type variables are constrained to implement
/// the same traits; trait mismatches are checked during monomorphization.
pub fn check_compatibility(tcx: TyCtxt, old_def: FnDef, new_def: FnDef) -> Result<(), String> {
    // TODO: Validate stubs that do not have body.
    // We could potentially look at the function signature to see if they match.
    // However, they will include region information which can make types different.
    let Some(old_body) = crate::kani_middle::checked_fn_def_body(tcx, old_def) else {
        return Ok(());
    };
    let Some(new_body) = crate::kani_middle::checked_fn_def_body(tcx, new_def) else {
        return Ok(());
    };
    // Check whether the arities match.
    if old_body.arg_locals().len() != new_body.arg_locals().len() {
        let msg = format!(
            "arity mismatch: original function/method `{}` takes {} argument(s), stub `{}` takes {}",
            crate::kani_middle::strip_local_crate_prefix(old_def.name()),
            old_body.arg_locals().len(),
            crate::kani_middle::strip_local_crate_prefix(new_def.name()),
            new_body.arg_locals().len(),
        );
        return Err(msg);
    }
    // Check whether the numbers of generic parameters match.
    let old_def_id = rustc_internal::internal(tcx, old_def.def_id());
    let new_def_id = rustc_internal::internal(tcx, new_def.def_id());
    let old_ty = rustc_internal::stable(tcx.type_of(old_def_id)).value;
    let new_ty = rustc_internal::stable(tcx.type_of(new_def_id)).value;
    let TyKind::RigidTy(RigidTy::FnDef(_, old_args)) = old_ty.kind() else {
        unreachable!("Expected function, but found {old_ty}")
    };
    let TyKind::RigidTy(RigidTy::FnDef(_, new_args)) = new_ty.kind() else {
        unreachable!("Expected function, but found {new_ty}")
    };

    let old_args_len = generic_args_len_without_self(&old_args);
    let new_args_len = generic_args_len_without_self(&new_args);

    // TODO: We should check for the parameter type too or replacement will fail.
    if old_args_len != new_args_len {
        let msg = format!(
            "mismatch in the number of generic parameters: original function/method `{}` takes {} generic parameters(s), stub `{}` takes {}",
            crate::kani_middle::strip_local_crate_prefix(old_def.name()),
            old_args_len,
            crate::kani_middle::strip_local_crate_prefix(new_def.name()),
            new_args_len,
        );
        return Err(msg);
    }
    // Check whether the types match. Index 0 refers to the returned value,
    // indices [1, `arg_count`] refer to the parameters.
    // We compare types up to renaming of generic parameters (fixes #1953).
    // Build a substitution from new generic params to old generic params by position.
    // We need to handle both the function's own params AND parent type params.
    // Collect all generic parameters in declaration order (sorted by `GenericParamDef::index`),
    // including both parent params (e.g., `T` from `impl<T> Foo<T>` or trait params) and the
    // function's own params.
    let collect_all_params = |mut def_id: DefId| {
        let mut params = Vec::new();
        loop {
            let generics = tcx.generics_of(def_id);
            params.extend(generics.own_params.iter());
            match generics.parent {
                Some(parent) => def_id = parent,
                None => {
                    params.sort_by_key(|p| p.index);
                    break params;
                }
            }
        }
    };
    let old_all_params = collect_all_params(old_def_id);
    let new_all_params = collect_all_params(new_def_id);

    // Build identity substitution for the new function, then override with
    // old generic arguments/params where positions match. Using identity_for_item ensures
    // parent type params (e.g., T in `impl<T> MyStruct<T>`) are included.
    let new_identity = ty::GenericArgs::identity_for_item(tcx, new_def_id);
    let mut rename_args: Vec<ty::GenericArg<'_>> = new_identity.iter().collect();

    // Filter out the trait `Self` parameter from `old_all_params` when the stub is a free
    // function or non-trait item without a `Self` parameter, so remaining parameters align
    // positionally with `new_all_params`.
    let old_has_self_param = old_all_params.iter().any(|p| p.name.as_str() == "Self");
    let new_has_self_param = new_all_params.iter().any(|p| p.name.as_str() == "Self");
    let old_effective_params: Vec<_> = if old_has_self_param && !new_has_self_param {
        old_all_params.iter().copied().filter(|p| p.name.as_str() != "Self").collect()
    } else {
        old_all_params.clone()
    };

    let old_identity = ty::GenericArgs::identity_for_item(tcx, old_def_id);
    // For inherent impls on a concrete type (e.g. `impl Foo<i32>`), `old_ty`'s args may be
    // instantiated with concrete types rather than the parent `Param(T)`. Extract the actual
    // args from `tcx.type_of(old_def_id)` so concrete parent args map to themselves rather than
    // an uninstantiated type parameter.
    let old_fn_args: Vec<ty::GenericArg<'_>> = match tcx.type_of(old_def_id).skip_binder().kind() {
        ty::FnDef(_, args) => args.skip_binder().iter().collect(),
        _ => old_identity.iter().collect(),
    };

    for (i, new_param) in new_all_params.iter().enumerate() {
        if i < old_effective_params.len() {
            let old_param = old_effective_params[i];
            let idx = new_param.index as usize;
            if idx < rename_args.len() {
                let old_arg = old_fn_args.get(old_param.index as usize).copied();
                match (&old_param.kind, &new_param.kind) {
                    (
                        ty::GenericParamDefKind::Type { .. },
                        ty::GenericParamDefKind::Type { .. },
                    ) => {
                        rename_args[idx] = match old_arg.and_then(|arg| arg.as_type()) {
                            Some(t) => ty::GenericArg::from(t),
                            None => ty::GenericArg::from(ty::Ty::new_param(
                                tcx,
                                old_param.index,
                                old_param.name,
                            )),
                        };
                    }
                    (ty::GenericParamDefKind::Lifetime, ty::GenericParamDefKind::Lifetime) => {
                        rename_args[idx] = match old_arg.and_then(|arg| arg.as_region()) {
                            Some(r) => ty::GenericArg::from(r),
                            None => ty::GenericArg::from(ty::Region::new_early_param(
                                tcx,
                                ty::EarlyParamRegion {
                                    index: old_param.index,
                                    name: old_param.name,
                                },
                            )),
                        };
                    }
                    (
                        ty::GenericParamDefKind::Const { .. },
                        ty::GenericParamDefKind::Const { .. },
                    ) => {
                        rename_args[idx] = match old_arg.and_then(|arg| arg.as_const()) {
                            Some(c) => ty::GenericArg::from(c),
                            None => ty::GenericArg::from(ty::Const::new_param(
                                tcx,
                                ty::ParamConst { index: old_param.index, name: old_param.name },
                            )),
                        };
                    }
                    _ => {} // Keep identity for mismatched kinds; type comparison will catch it
                }
            }
        }
    }

    // Compare types from the MIR bodies with generic parameter renaming applied.
    // MIR body types already have regions erased, so lifetime differences
    // (e.g., &'a self vs &char) don't cause false mismatches.
    // The renaming substitution ensures different generic parameter names
    // (e.g., T vs S) don't cause false mismatches either (fixes #1953).
    // Note: Lifetime mismatches may still cause verification failures (#2007).
    let rename_args = tcx.mk_args(&rename_args);
    debug!(
        old = %old_def.name(),
        new = %new_def.name(),
        ?old_args,
        ?new_args,
        ?old_all_params,
        ?new_all_params,
        ?old_fn_args,
        ?rename_args,
        "check_compatibility rename"
    );

    let old_ret_ty = old_body.ret_local().ty;
    let new_ret_ty = new_body.ret_local().ty;
    let old_ret_internal = rustc_internal::internal(tcx, old_ret_ty);
    let new_ret_internal = rustc_internal::internal(tcx, new_ret_ty);
    let new_ret_renamed =
        EarlyBinder::bind(tcx, new_ret_internal).instantiate(tcx, rename_args).skip_normalization();

    let mut diff = vec![];
    // Error messages show the user's original types (before renaming) for clarity.
    if old_ret_internal != new_ret_renamed {
        diff.push(format!("Expected return type `{old_ret_ty}`, but found `{new_ret_ty}`"));
    }
    for (i, (old_arg, new_arg)) in
        old_body.arg_locals().iter().zip(new_body.arg_locals().iter()).enumerate()
    {
        let old_ty_internal = rustc_internal::internal(tcx, old_arg.ty);
        let new_ty_internal = rustc_internal::internal(tcx, new_arg.ty);
        let new_renamed = EarlyBinder::bind(tcx, new_ty_internal)
            .instantiate(tcx, rename_args)
            .skip_normalization();
        if old_ty_internal != new_renamed {
            diff.push(format!(
                "Expected type `{}` for parameter {}, but found `{}`",
                old_arg.ty,
                i + 1,
                new_arg.ty
            ));
        }
    }
    if !diff.is_empty() {
        Err(format!(
            "Cannot stub `{}` by `{}`.\n - {}",
            crate::kani_middle::strip_local_crate_prefix(old_def.name()),
            crate::kani_middle::strip_local_crate_prefix(new_def.name()),
            diff.iter().join("\n - ")
        ))
    } else {
        // Note: Lifetime mismatches between the original and stub are not currently
        // detected (#2007). Differing lifetimes (e.g., `-> &'static T` vs `-> &'a T`)
        // can cause subtle verification failures such as "dereference failure: dead object".
        Ok(())
    }
}

/// Validate that an instance body can be instantiated.
///
/// Stubbing may cause an instance to not be correctly instantiated since we delay checking its
/// generic bounds.
///
/// In stable MIR, trying to retrieve an `Instance::body()` will ICE if we cannot evaluate a
/// constant as expected. For now, use internal APIs to anticipate this issue.
pub fn validate_stub_const(tcx: TyCtxt, instance: Instance) -> bool {
    debug!(?instance, "validate_instance");
    let item = CrateItem::try_from(instance).unwrap();
    let internal_instance = rustc_internal::internal(tcx, instance);
    let mut checker = StubConstChecker::new(tcx, internal_instance, item);
    checker.visit_body(&item.expect_body());
    checker.is_valid()
}

struct StubConstChecker<'tcx> {
    tcx: TyCtxt<'tcx>,
    instance: ty::Instance<'tcx>,
    source: CrateItem,
    is_valid: bool,
}

impl<'tcx> StubConstChecker<'tcx> {
    fn new(tcx: TyCtxt<'tcx>, instance: ty::Instance<'tcx>, source: CrateItem) -> Self {
        StubConstChecker { tcx, instance, is_valid: true, source }
    }
    fn monomorphize<T>(&self, value: T) -> T
    where
        T: TypeFoldable<TyCtxt<'tcx>>,
    {
        trace!(instance=?self.instance, ?value, "monomorphize");
        self.instance.instantiate_mir_and_normalize_erasing_regions(
            self.tcx,
            TypingEnv::fully_monomorphized(),
            EarlyBinder::bind(self.tcx, value),
        )
    }

    fn is_valid(&self) -> bool {
        self.is_valid
    }
}

impl MirVisitor for StubConstChecker<'_> {
    /// Collect constants that are represented as static variables.
    fn visit_const_operand(&mut self, constant: &ConstOperand, location: Location) {
        let const_ = self.monomorphize(rustc_internal::internal(self.tcx, &constant.const_));
        debug!(?constant, ?location, ?const_, "visit_constant");
        match const_ {
            Const::Val(..) | Const::Ty(..) => {}
            Const::Unevaluated(un_eval, _) => {
                // Thread local fall into this category.
                if self
                    .tcx
                    .const_eval_resolve(TypingEnv::fully_monomorphized(), un_eval, DUMMY_SP)
                    .is_err()
                {
                    // The `monomorphize` call should have evaluated that constant already.
                    let tcx = self.tcx;
                    let mono_const = &un_eval;
                    let implementor = match mono_const.args.as_slice() {
                        [one] => one.as_type().unwrap(),
                        _ => unreachable!(),
                    };
                    let trait_ = tcx.trait_of_assoc(mono_const.def).unwrap();
                    let msg = format!(
                        "Type `{implementor}` does not implement trait `{}`. \
        This is likely because `{}` is used as a stub but its \
        generic bounds are not being met.",
                        tcx.def_path_str(trait_),
                        crate::kani_middle::strip_local_crate_prefix(self.source.name())
                    );
                    tcx.dcx().span_err(rustc_internal::internal(self.tcx, location.span()), msg);
                    self.is_valid = false;
                }
            }
        };
    }
}
