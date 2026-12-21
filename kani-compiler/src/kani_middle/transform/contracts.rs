// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
//! This module contains code related to the MIR-to-MIR pass to enable contracts.
use crate::args::{BackendOption, ReachabilityType};
use crate::kani_middle::abi::LayoutOf;
use crate::kani_middle::attributes::KaniAttributes;
use crate::kani_middle::codegen_units::{CodegenUnit, Stubs};
use crate::kani_middle::kani_functions::{KaniHook, KaniIntrinsic, KaniModel};
use crate::kani_middle::transform::body::{
    CheckType, InsertPosition, MutableBody, SourceInstruction, synthetic_source_info,
};
use crate::kani_middle::transform::{TransformPass, TransformationType};
use crate::kani_queries::QueryDb;
use cbmc::{InternString, InternedString};
use rustc_middle::ty::TyCtxt;
use rustc_public::abi::{FieldsShape, ValueRepr};
use rustc_public::mir::mono::Instance;
use rustc_public::mir::{
    AggregateKind, BasicBlock, BinOp, Body, CastKind, ConstOperand, Mutability, Operand, Place,
    ProjectionElem, RawPtrKind, Rvalue, SwitchTargets, Terminator, TerminatorKind,
    VarDebugInfoContents, WithRetag,
};
use rustc_public::rustc_internal;
use rustc_public::ty::{
    AdtKind, ClosureDef, FnDef, GenericArgKind, GenericArgs, MirConst, RigidTy, Ty, TyKind,
    TypeAndMut, UintTy,
};
use rustc_public::{CrateDef, CrateDefType};
use rustc_span::Symbol;
use std::collections::HashSet;
use std::fmt::Debug;
use tracing::{debug, trace};

/// Lower `any_modifies` and `write_any` in contract closures.
///
/// `any_modifies` is replaced with `any`, or with `any_raw` for a thin raw pointer
/// or a nonempty tuple of thin raw pointers (CBMC backend only).
/// `write_any` is replaced with `write_any_slim`, `write_any_slice`, or `write_any_str`
/// according to the pointee type.
#[derive(Debug, Clone)]
pub struct AnyModifiesPass {
    kani_any: Option<FnDef>,
    kani_any_raw: Option<FnDef>,
    kani_any_modifies: Option<FnDef>,
    kani_write_any: Option<FnDef>,
    kani_write_any_slim: Option<FnDef>,
    kani_write_any_slice: Option<FnDef>,
    kani_write_any_str: Option<FnDef>,
    target_fn: Option<InternedString>,
}

impl TransformPass for AnyModifiesPass {
    fn transformation_type() -> TransformationType
    where
        Self: Sized,
    {
        TransformationType::Stubbing
    }

    fn is_enabled(&self, query_db: &QueryDb) -> bool
    where
        Self: Sized,
    {
        // TODO: Check if the harness has proof_for_contract
        query_db.args().unstable_features.iter().any(|arg| arg == "function-contracts")
            && self.kani_any.is_some()
    }

    /// Transform the function body by replacing it with the stub body.
    fn transform(&mut self, tcx: TyCtxt, body: Body, instance: Instance) -> (bool, Body) {
        trace!(function=?instance.name(), "AnyModifiesPass::transform");

        if instance.def.def_id() == self.kani_any.unwrap().def_id() {
            // Ensure kani::any is valid.
            self.any_body(tcx, body)
        } else if instance.ty().kind().is_closure() {
            // Replace any modifies occurrences. They should only happen in the contract closures.
            self.replace_any_modifies(body)
        } else {
            (false, body)
        }
    }
}

impl AnyModifiesPass {
    /// Build the pass with non-extern function stubs.
    pub fn new(tcx: TyCtxt, queries: &QueryDb, unit: &CodegenUnit) -> AnyModifiesPass {
        let kani_fns = queries.kani_functions();
        let kani_any = kani_fns.get(&KaniModel::Any.into()).copied();
        let kani_any_modifies = kani_fns.get(&KaniIntrinsic::AnyModifies.into()).copied();
        let kani_write_any = kani_fns.get(&KaniIntrinsic::WriteAny.into()).copied();
        let kani_write_any_slim = kani_fns.get(&KaniModel::WriteAnySlim.into()).copied();
        let kani_write_any_slice = kani_fns.get(&KaniModel::WriteAnySlice.into()).copied();
        let kani_write_any_str = kani_fns.get(&KaniModel::WriteAnyStr.into()).copied();
        let target_fn = if let Some(harness) = unit.harnesses.first() {
            let attributes = KaniAttributes::for_instance(tcx, *harness);
            attributes.proof_for_contract().map(|symbol| symbol.unwrap().as_str().intern())
        } else {
            None
        };
        AnyModifiesPass {
            kani_any,
            kani_any_raw: contract_any_raw(queries),
            kani_any_modifies,
            kani_write_any,
            kani_write_any_slim,
            kani_write_any_slice,
            kani_write_any_str,
            target_fn,
        }
    }

    /// Replace calls to `any_modifies` by `any` (or `any_raw`, see above) and calls to
    /// `write_any` by the model for the pointee type.
    fn replace_any_modifies(&self, mut body: Body) -> (bool, Body) {
        let mut changed = false;
        let mut raw_returns = Vec::new();
        let locals = body.locals().to_vec();
        for (bb_idx, bb) in body.blocks.iter_mut().enumerate() {
            let TerminatorKind::Call { func, args, destination, target, .. } =
                &mut bb.terminator.kind
            else {
                continue;
            };
            if let TyKind::RigidTy(RigidTy::FnDef(def, instance_args)) =
                func.ty(&locals).unwrap().kind()
                && Some(def) == self.kani_any_modifies
            {
                let mut generator = self.kani_any.unwrap();
                if let (Some(any_raw), Some(target)) = (self.kani_any_raw, *target) {
                    let ret_ty = *instance_args.0[0].expect_ty();
                    if is_thin_raw_pointer(ret_ty) {
                        generator = any_raw;
                    } else if let TyKind::RigidTy(RigidTy::Tuple(fields)) = ret_ty.kind()
                        && !fields.is_empty()
                        && fields.iter().copied().all(is_thin_raw_pointer)
                    {
                        raw_returns.push((bb_idx, destination.clone(), target, fields));
                        continue;
                    }
                }
                let instance = Instance::resolve(generator, &instance_args).unwrap();
                let literal = MirConst::try_new_zero_sized(instance.ty()).unwrap();
                let span = bb.terminator.source_info.span;
                let new_func = ConstOperand { span, user_ty: None, const_: literal };
                *func = Operand::Constant(new_func);
                changed = true;
            }

            // if this is a valid kani::write_any function
            if let TyKind::RigidTy(RigidTy::FnDef(def, instance_args)) =
                func.ty(&locals).unwrap().kind()
                && Some(def) == self.kani_write_any
                && args.len() == 1
                && let Some(fn_sig) = func.ty(&locals).unwrap().kind().fn_sig()
                && let Some(TypeAndMut { ty: internal_type, mutability: _ }) =
                    fn_sig.skip_binder().inputs()[0].kind().builtin_deref(true)
            {
                // case on the type of the input
                if let TyKind::RigidTy(RigidTy::Slice(elem_ty)) = internal_type.kind() {
                    //if the input is a slice `[T]`, use write_any_slice. Note that
                    //`write_any_slice<T>(slice: *mut [T])` is generic over the *element* type
                    //`T`, whereas `instance_args` holds the pointee type `[T]`. Resolving with
                    //`instance_args` here would incorrectly produce `write_any_slice<[T]>`
                    //(i.e. a `*mut [[T]]`), so we resolve with the element type instead.
                    let elem_args = GenericArgs(vec![GenericArgKind::Type(elem_ty)]);
                    let instance =
                        Instance::resolve(self.kani_write_any_slice.unwrap(), &elem_args).unwrap();
                    let literal = MirConst::try_new_zero_sized(instance.ty()).unwrap();
                    let span = bb.terminator.source_info.span;
                    let new_func = ConstOperand { span, user_ty: None, const_: literal };
                    *func = Operand::Constant(new_func);
                } else if let TyKind::RigidTy(RigidTy::Str) = internal_type.kind() {
                    //if the input is a str, use write_any_str
                    let instance =
                        Instance::resolve(self.kani_write_any_str.unwrap(), &instance_args)
                            .unwrap();
                    let literal = MirConst::try_new_zero_sized(instance.ty()).unwrap();
                    let span = bb.terminator.source_info.span;
                    let new_func = ConstOperand { span, user_ty: None, const_: literal };
                    *func = Operand::Constant(new_func);
                } else {
                    //otherwise, use write_any_slim
                    let instance =
                        Instance::resolve(self.kani_write_any_slim.unwrap(), &instance_args)
                            .unwrap();
                    let literal = MirConst::try_new_zero_sized(instance.ty()).unwrap();
                    let span = bb.terminator.source_info.span;
                    let new_func = ConstOperand { span, user_ty: None, const_: literal };
                    *func = Operand::Constant(new_func);
                }
                changed = true;
            }
        }

        if raw_returns.is_empty() {
            return (changed, body);
        }

        // Entries are only added when the raw pointer generator is available.
        let any_raw = self.kani_any_raw.unwrap();
        let mut body = MutableBody::from(body);
        for (bb, destination, target, fields) in raw_returns {
            let mut source = SourceInstruction::Terminator { bb };
            let span = source.span(body.blocks());
            body.replace_terminator(
                &source,
                Terminator {
                    kind: TerminatorKind::Goto { target },
                    source_info: synthetic_source_info(span),
                },
            );

            // Generate pointer values independently, then assign the original tuple place.
            let mut operands = Vec::with_capacity(fields.len());
            for ty in fields {
                let args = GenericArgs(vec![GenericArgKind::Type(ty)]);
                let instance = Instance::resolve(any_raw, &args).unwrap();
                let local = Place::from(body.new_local(ty, span, Mutability::Not));
                body.insert_call(
                    &instance,
                    &mut source,
                    InsertPosition::Before,
                    vec![],
                    local.clone(),
                );
                operands.push(Operand::Move(local));
            }
            body.assign_to(
                destination,
                Rvalue::Aggregate(AggregateKind::Tuple, operands),
                &mut source,
                InsertPosition::Before,
            );
        }
        (true, body.into())
    }

    /// Check if T::Arbitrary requirement for `kani::any()` is met after replacement.
    ///
    /// If it T does not implement arbitrary, generate error and delete body to interrupt analysis.
    fn any_body(&self, tcx: TyCtxt, mut body: Body) -> (bool, Body) {
        let mut valid = true;
        let locals = body.locals().to_vec();
        for bb in body.blocks.iter_mut() {
            let TerminatorKind::Call { func, .. } = &mut bb.terminator.kind else {
                continue;
            };
            if let TyKind::RigidTy(RigidTy::FnDef(def, args)) = func.ty(&locals).unwrap().kind() {
                match Instance::resolve(def, &args) {
                    Ok(_) => {}
                    Err(e) => {
                        valid = false;
                        debug!(?e, "AnyModifiesPass::any_body failed");
                        let receiver_ty = args.0[0].expect_ty();
                        let msg = if let Some(target_fn) = self.target_fn {
                            format!(
                                "`{receiver_ty}` doesn't implement `kani::Arbitrary`.\
                                        Please, check `{}` contract.",
                                target_fn,
                            )
                        } else {
                            format!("`{receiver_ty}` doesn't implement `kani::Arbitrary`.")
                        };
                        tcx.dcx()
                            .struct_span_err(
                                rustc_internal::internal(tcx, bb.terminator.source_info.span),
                                msg,
                            )
                            .with_help(
                                "All objects in the modifies clause must implement the Arbitrary. \
                                 The return type must also implement the Arbitrary trait if you \
                                 are checking recursion or using verified stub.",
                            )
                            .emit();
                    }
                }
            }
        }
        if valid {
            (true, body)
        } else {
            let mut new_body = MutableBody::from(body);
            new_body.clear_body(TerminatorKind::Unreachable);
            (true, new_body.into())
        }
    }
}

fn contract_any_raw(queries: &QueryDb) -> Option<FnDef> {
    queries.kani_functions().get(&KaniHook::AnyRaw.into()).copied().filter(|_| {
        match queries.args().backend {
            #[cfg(feature = "cprover")]
            BackendOption::CProver => true,
            #[cfg(feature = "llbc")]
            BackendOption::Llbc => false,
        }
    })
}

fn is_thin_raw_pointer(ty: Ty) -> bool {
    matches!(ty.kind(), TyKind::RigidTy(RigidTy::RawPtr(..)))
        && ty.layout().is_ok_and(|layout| matches!(layout.shape().value_repr, ValueRepr::Scalar(_)))
}

/// This pass will transform functions annotated with contracts based on the harness configuration.
///
/// Functions with contract will always follow the same structure:
///
/// ```ignore
/// #[kanitool::recursion_check = "__kani_recursion_check_modify"]
/// #[kanitool::checked_with = "__kani_check_modify"]
/// #[kanitool::replaced_with = "__kani_replace_modify"]
/// #[kanitool::asserted_with = "__kani_assert_modify"]
/// #[kanitool::modifies_wrapper = "__kani_modifies_modify"]
/// fn name_fn(ptr: &mut u32) {
///     #[kanitool::fn_marker = "kani_register_contract"]
///     pub const fn kani_register_contract<T, F: FnOnce() -> T>(f: F) -> T {
///         kani::panic("internal error: entered unreachable code: ")
///     }
///     let kani_contract_mode = kani::internal::mode();
///     match kani_contract_mode {
///         kani::internal::RECURSION_CHECK => {
///             #[kanitool::is_contract_generated(recursion_check)]
///             let mut __kani_recursion_check_name_fn = || { /* recursion check body */ };
///             kani_register_contract(__kani_recursion_check_modify)
///         }
///         kani::internal::REPLACE => {
///             #[kanitool::is_contract_generated(replace)]
///             let mut __kani_replace_name_fn = || { /* replace body */ };
///             kani_register_contract(__kani_replace_name_fn)
///         }
///         kani::internal::SIMPLE_CHECK => {
///             #[kanitool::is_contract_generated(check)]
///             let mut __kani_check_name_fn = || { /* check body */ };
///             kani_register_contract(__kani_check_name_fn)
///         }
///         kani::internal::ASSERT => {
///             #[kanitool::is_contract_generated(assert)]
///             let mut __kani_check_name_fn = || { /* assert body */ };
///             kani_register_contract(__kani_assert_name_fn)
///         }
///         _ => { /* original body */ }
///     }
/// }
/// ```
///
/// This pass will perform the following operations:
/// 1. For functions with contract that are not being used for check or replacement:
///    - Set `kani_contract_mode` to the value ORIGINAL.
///    - Replace the generated closures body with unreachable.
/// 2. For functions with contract that are being used:
///    - Set `kani_contract_mode` to the value corresponding to the expected usage.
///    - Replace the non-used generated closures body with unreachable.
/// 3. Replace the body of `kani_register_contract` by `kani::internal::run_contract_fn` to
///    invoke the closure.
#[derive(Debug, Default, Clone)]
pub struct FunctionWithContractPass {
    /// Function that is being checked, if any.
    check_fn: Option<FnDef>,
    /// Functions that should be stubbed by their contract.
    replace_fns: HashSet<FnDef>,
    /// Explicit replacements active in this harness.
    stubs: Stubs,
    /// Should we interpret contracts as assertions? (true iff the no-assert-contracts option is not passed)
    assert_contracts: bool,
    /// Functions annotated with contract attributes will contain contract closures even if they
    /// are not to be used in this harness.
    /// In order to avoid bringing unnecessary logic, we clear their body.
    unused_closures: HashSet<ClosureDef>,
    /// Cache KaniRunContract function used to implement contracts.
    run_contract_fn: Option<FnDef>,
    /// Cache of the InContractClauseModel function used to dispatch calls to
    /// the function under contract verification to its contract replacement
    /// when they occur during evaluation of another contract's clauses.
    in_clause_fn: Option<FnDef>,
    /// Cache `kani::any` used to detect `Arbitrary` cycles in verified stubs.
    kani_any: Option<FnDef>,
    /// Instances we already ran the `Arbitrary` cycle check on, so we only report
    /// once each. Keyed by monomorphized instance so that distinct
    /// instantiations of a generic target are each checked.
    arbitrary_cycle_checked: HashSet<Instance>,
    /// Cache the model that tells whether a pointer may be the value of a reference, and the
    /// check that asserts it for the references in the arguments of verified stubs.
    is_dereferenceable_ref: Option<FnDef>,
    safety_check: Option<CheckType>,
}

impl TransformPass for FunctionWithContractPass {
    fn transformation_type() -> TransformationType
    where
        Self: Sized,
    {
        TransformationType::Stubbing
    }

    fn is_enabled(&self, _query_db: &QueryDb) -> bool
    where
        Self: Sized,
    {
        true
    }

    fn transform_instance(&self, instance: Instance, body_source: Instance) -> Instance {
        if let RigidTy::FnDef(def, _) = instance.ty().kind().rigid().unwrap()
            && (self.check_fn == Some(*def) || self.replace_fns.contains(def))
        {
            // Explicit contract checks and verified stubs retain their selected target.
            instance
        } else {
            body_source
        }
    }

    /// Transform the function body by replacing it with the stub body.
    fn transform(&mut self, tcx: TyCtxt, body: Body, instance: Instance) -> (bool, Body) {
        trace!(function=?instance.name(), "FunctionWithContractPass::transform");
        match instance.ty().kind().rigid().unwrap() {
            RigidTy::FnDef(def, args) => {
                if let Some(mode) = self.contract_mode(tcx, *def) {
                    if mode == ContractMode::RecursiveCheck {
                        check_mutual_recursion(tcx, *def, &body);
                    }
                    // Key the dedup on the monomorphized instance, not the
                    // `FnDef`: a generic `stub_verified` target can be
                    // instantiated at several types, and each instantiation has
                    // its own return type and so its own potential cycle.
                    if mode == ContractMode::Replace
                        && self.arbitrary_cycle_checked.insert(instance)
                    {
                        self.check_arbitrary_cycle(tcx, *def, args);
                    }
                    self.mark_unused(tcx, *def, &body, mode);
                    let mut new_body = self.set_mode(tcx, body, mode);
                    if mode == ContractMode::Replace {
                        new_body = self.check_reference_arguments(tcx, *def, new_body);
                    }
                    (true, new_body)
                } else if KaniAttributes::for_instance(tcx, instance).fn_marker()
                    == Some(Symbol::intern("kani_register_contract"))
                {
                    let run = Instance::resolve(self.run_contract_fn.unwrap(), args).unwrap();
                    (true, run.body().unwrap())
                } else {
                    // Not a contract annotated function
                    (false, body)
                }
            }
            RigidTy::Closure(def, _args) => {
                if self.unused_closures.contains(def) {
                    // Delete body and mark it as unreachable.
                    let mut new_body = MutableBody::from(body);
                    new_body.clear_body(TerminatorKind::Unreachable);
                    (true, new_body.into())
                } else {
                    // Not a contract annotated function
                    (false, body)
                }
            }
            _ => {
                /* static variables case */
                (false, body)
            }
        }
    }
}

impl FunctionWithContractPass {
    /// Build the pass by collecting which functions we are stubbing and which ones we are
    /// verifying.
    pub fn new(tcx: TyCtxt, queries: &QueryDb, unit: &CodegenUnit) -> FunctionWithContractPass {
        if let Some(harness) = unit.harnesses.first() {
            let (check_fn, replace_fns) = {
                let harness_generic_args = harness.args().0;
                // Manual harnesses have no arguments, so if there are generic arguments,
                // we know this is an automatic harness
                if matches!(queries.args().reachability_analysis, ReachabilityType::AllFns)
                    && !harness_generic_args.is_empty()
                {
                    let kind = harness.args().0[0].expect_ty().kind();
                    let (fn_to_verify_def, _) = kind.fn_def().unwrap();
                    // For automatic harnesses, the target is the function to verify,
                    // and stubs are empty.
                    (Some(fn_to_verify_def), HashSet::default())
                } else {
                    let attrs = KaniAttributes::for_instance(tcx, *harness);
                    let check_fn = attrs.interpret_for_contract_attribute();
                    let replace_fns: HashSet<_> =
                        attrs.interpret_stub_verified_attribute().into_iter().collect();
                    (check_fn, replace_fns)
                }
            };
            let run_contract_fn =
                queries.kani_functions().get(&KaniModel::RunContract.into()).copied();
            assert!(run_contract_fn.is_some(), "Failed to find Kani run contract function");
            let in_clause_fn =
                queries.kani_functions().get(&KaniModel::InContractClause.into()).copied();
            assert!(in_clause_fn.is_some(), "Failed to find Kani in-contract-clause function");
            FunctionWithContractPass {
                check_fn,
                replace_fns,
                stubs: unit.stubs.clone(),
                assert_contracts: !queries.args().no_assert_contracts,
                unused_closures: Default::default(),
                run_contract_fn,
                in_clause_fn,
                kani_any: queries.kani_functions().get(&KaniModel::Any.into()).copied(),
                arbitrary_cycle_checked: Default::default(),
                is_dereferenceable_ref: queries
                    .kani_functions()
                    .get(&KaniModel::IsDereferenceableRef.into())
                    .copied(),
                safety_check: Some(CheckType::new_safety_check_assert_assume(queries)),
            }
        } else {
            // If reachability mode is PubFns or Tests, we just remove any contract logic.
            // Note that in this path there is no proof harness.
            FunctionWithContractPass::default()
        }
    }

    /// Functions with contract have the following structure:
    /// ```ignore
    /// fn original([self], args*) {
    ///    let kani_contract_mode = kani::internal::mode(); // ** Replace this call
    ///    match kani_contract_mode {
    ///        kani::internal::RECURSION_CHECK => {
    ///            let closure = |/*args*/|{ /*body*/};
    ///            kani_register_contract(closure) // ** Replace this call
    ///        }
    ///        kani::internal::REPLACE => {
    ///            // same as above
    ///        }
    ///        kani::internal::SIMPLE_CHECK => {
    ///            // same as above
    ///        }
    ///        kani::internal::ASSERT => {
    ///            // same as above
    ///        }
    ///        _ => { /* original code */}
    ///    }
    /// }
    /// ```
    /// See function `handle_untouched` inside `kani_macros`.
    ///
    /// Thus, we need to:
    /// 1. Initialize `kani_contract_mode` variable to the value corresponding to the mode.
    ///
    /// Thus replace this call:
    /// ```ignore
    ///    let kani_contract_mode = kani::internal::mode(); // ** Replace this call
    /// ```
    /// by:
    /// ```ignore
    ///    let kani_contract_mode = mode_const;
    ///    goto bbX;
    /// ```
    /// 2. Replace `kani_register_contract` by the call to the closure.
    fn set_mode(&self, tcx: TyCtxt, body: Body, mode: ContractMode) -> Body {
        debug!(?mode, "set_mode");
        let mut new_body = MutableBody::from(body);
        let (mut mode_call, ret, target) = new_body
            .blocks()
            .iter()
            .enumerate()
            .find_map(|(bb_idx, bb)| {
                if let TerminatorKind::Call { func, target, destination, .. } = &bb.terminator.kind
                {
                    let (callee, _) = func.ty(new_body.locals()).unwrap().kind().fn_def()?;
                    let marker = KaniAttributes::for_def_id(tcx, callee.def_id()).fn_marker();
                    if marker.is_some_and(|s| s.as_str() == "kani_contract_mode") {
                        return Some((
                            SourceInstruction::Terminator { bb: bb_idx },
                            destination.clone(),
                            target.unwrap(),
                        ));
                    }
                }
                None
            })
            .unwrap();

        let span = mode_call.span(new_body.blocks());
        let mode_const = new_body.new_uint_operand(mode as _, UintTy::U8, span);
        if matches!(
            mode,
            ContractMode::SimpleCheck | ContractMode::RecursiveCheck | ContractMode::Assert
        ) {
            // Calls occurring during the evaluation of *contract clauses* of
            // other functions are dispatched to the original body (mode 0,
            // exact semantics) rather than the mode selected for normal
            // calls, by computing the mode at runtime as
            // `mode * (1 - in_contract_clause())`:
            //
            // * For check modes: while the harness is checking the contract
            //   of this function, the function may also be called from
            //   contract clauses of other functions in the harness's call
            //   graph (e.g. a postcondition mentioning `NonNull::as_ptr`
            //   evaluated while `as_ptr` itself is under verification). Such
            //   calls must not be dispatched to the check closure: they
            //   would consume the single top-level contract check and run
            //   write-set instrumentation in the clause's context. (Unlike
            //   dispatching to the contract replacement, the original body
            //   does not require the return type to implement Arbitrary.)
            //
            // * For assert mode: asserting the contracts of dependencies
            //   (the default since #3802) is an aid for detecting API misuse
            //   in user code; re-asserting them for calls made by *contract
            //   clauses* checks specification-level plumbing at a
            //   multiplicative cost. Clause evaluation is meant to compute a
            //   predicate over the pre-/post-states, and the functions it
            //   calls are best executed with their exact semantics (their
            //   bodies remain fully inlined and UB-checked either way).
            let in_clause_instance =
                Instance::resolve(self.in_clause_fn.unwrap(), &GenericArgs(vec![])).unwrap();
            let in_clause_local = new_body.new_local(Ty::bool_ty(), span, Mutability::Mut);
            new_body.insert_call(
                &in_clause_instance,
                &mut mode_call,
                InsertPosition::Before,
                vec![],
                Place::from(in_clause_local),
            );
            let u8_ty = Ty::from_rigid_kind(RigidTy::Uint(UintTy::U8));
            let in_clause_u8 = new_body.insert_assignment(
                Rvalue::Cast(
                    CastKind::IntToInt,
                    Operand::Move(Place::from(in_clause_local)),
                    u8_ty,
                ),
                &mut mode_call,
                InsertPosition::Before,
            );
            let one_const = new_body.new_uint_operand(1, UintTy::U8, span);
            let not_in_clause = new_body.insert_binary_op(
                BinOp::Sub,
                one_const,
                Operand::Move(Place::from(in_clause_u8)),
                &mut mode_call,
                InsertPosition::Before,
            );
            new_body.assign_to(
                ret.clone(),
                Rvalue::BinaryOp(BinOp::Mul, mode_const, Operand::Move(Place::from(not_in_clause))),
                &mut mode_call,
                InsertPosition::Before,
            );
        } else {
            new_body.assign_to(
                ret.clone(),
                Rvalue::Use(mode_const, WithRetag::No),
                &mut mode_call,
                InsertPosition::Before,
            );
        }
        new_body.replace_terminator(
            &mode_call,
            Terminator {
                kind: TerminatorKind::Goto { target },
                source_info: synthetic_source_info(span),
            },
        );

        new_body.into()
    }

    /// Return which contract mode to use for this function if any.
    /// Note that the Check and Replace modes take precedence over the Assert mode.
    /// This precedence ensures that a given `target` of a proof_for_contract(target) or stub_verified(target)
    /// use their Check or Replace closures, respectively, rather than the Assert closure.
    fn contract_mode(&self, tcx: TyCtxt, fn_def: FnDef) -> Option<ContractMode> {
        let kani_attributes = KaniAttributes::for_def_id(tcx, fn_def.def_id());
        kani_attributes.has_contract().then(|| {
            if self.check_fn == Some(fn_def) {
                if kani_attributes.has_recursion() {
                    ContractMode::RecursiveCheck
                } else {
                    ContractMode::SimpleCheck
                }
            } else if self.replace_fns.contains(&fn_def) {
                ContractMode::Replace
            } else if self.assert_contracts {
                ContractMode::Assert
            } else {
                ContractMode::Original
            }
        })
    }

    /// Detect the `stub_verified` / `Arbitrary` cycle described in
    /// <https://github.com/model-checking/kani/pull/4571>.
    ///
    /// A contract replacement can havoc its own return value with
    /// `kani::any::<Ret>()` (see `initial_replace_stmts` in `kani_macros`, where
    /// `any_modifies` is emitted and later rewritten to `kani::any` by
    /// [`AnyModifiesPass`]). So if `Ret`'s `Arbitrary` implementation reaches the
    /// stubbed function again, the replacement calls itself through
    /// `Arbitrary::any`:
    ///
    /// ```text
    /// normalize -> replace closure -> kani::any::<Wrapper> ->
    ///     <Wrapper as Arbitrary>::any -> Wrapper::new -> normalize -> ...
    /// ```
    ///
    /// This recursion is unbounded and has no fixpoint, so CBMC unwinds until it
    /// exhausts memory. Report it at compile time instead, since the alternative
    /// is a silent multi-minute hang followed by an out-of-memory message that
    /// does not name the cause.
    fn check_arbitrary_cycle(&self, tcx: TyCtxt, fn_def: FnDef, args: &GenericArgs) {
        let Some(kani_any) = self.kani_any else { return };
        let Ok(instance) = Instance::resolve(fn_def, args) else { return };
        // Bail rather than ICE if the ABI is not computable; this check is
        // diagnostic-only, so failing to run it just leaves prior behavior.
        let Ok(fn_abi) = instance.fn_abi() else { return };
        let ret_ty = fn_abi.ret.ty;

        // Resolve `kani::any::<Ret>`. This fails when `Ret` does not implement
        // `Arbitrary`, which `AnyModifiesPass::any_body` already diagnoses.
        let any_args = GenericArgs(vec![GenericArgKind::Type(ret_ty)]);
        let Ok(any_instance) = Instance::resolve(kani_any, &any_args) else { return };

        let Some(path) =
            find_call_path(tcx, &any_instance, &instance, &self.stubs, &mut HashSet::new())
        else {
            return;
        };

        let fn_name = tcx.def_path_str(rustc_internal::internal(tcx, fn_def.def_id()));
        let span = rustc_internal::internal(tcx, fn_def.span());
        // Render one uniform `-> callee` entry per line, ending at the stubbed
        // function itself. The leading `kani::any::<Ret>` frame is dropped: the
        // note above already names it, and starting at the `Arbitrary::any` call
        // is where the recursion actually begins. Instance names are used
        // throughout so the trace is consistently crate-qualified.
        let trace = path
            .iter()
            .skip(1)
            .chain(std::iter::once(&instance.name()))
            .map(|frame| format!("    -> {frame}"))
            .collect::<Vec<_>>()
            .join("\n");
        tcx.dcx()
            .struct_span_err(
                span,
                format!(
                    "`{fn_name}` is used as a verified stub, but generating an \
                     arbitrary value of its return type `{ret_ty}` calls \
                     `{fn_name}` again"
                ),
            )
            .with_note(format!(
                "the contract replacement havocs its return value with \
                 `kani::any::<{ret_ty}>()`, so this forms an unbounded recursion:\n\
                 {trace}"
            ))
            .with_help(format!(
                "derive `Arbitrary` for `{ret_ty}` instead of implementing it manually, \
                 or avoid calling `{fn_name}` from the `Arbitrary` implementation"
            ))
            .emit();
    }

    /// Assert, where a function that the harness replaces by its contract starts, that the
    /// references in its arguments are valid.
    ///
    /// Producing an invalid reference is undefined behavior even if it is never dereferenced.
    /// The body of the function checks the references that it dereferences, but its contract
    /// replacement (`stub_verified`) dereferences none, and the proof of the contract
    /// (`proof_for_contract`) only covers calls whose references are valid. So without these
    /// checks, a harness that passes a dangling reference to a verified stub would verify. Each
    /// reference must be non-null, aligned, and its pointee zero-sized or within one live
    /// allocation, see `is_dereferenceable_ref`. The pointee does not have to be initialized.
    ///
    /// The references are found from the types of the arguments in this instance, see
    /// [collect_references].
    fn check_reference_arguments(&self, tcx: TyCtxt, fn_def: FnDef, body: Body) -> Body {
        let (Some(model), Some(check_type)) = (self.is_dereferenceable_ref, &self.safety_check)
        else {
            return body;
        };
        let mut new_body = MutableBody::from(body);
        let mut arg_references = vec![];
        for arg in 1..=new_body.arg_count() {
            let name = new_body
                .var_debug_info()
                .iter()
                .find(|info| info.argument_index == Some(arg as u16) && info.local() == Some(arg))
                .map(|info| info.name.clone());
            let path = ArgPath { arg, name, projection: String::new() };
            let mut references = vec![];
            collect_references(new_body.locals()[arg].ty, Place::from(arg), path, &mut references);
            if !references.is_empty() {
                arg_references.push((arg, references));
            }
        }
        if arg_references.is_empty() {
            return new_body.into();
        }
        let checker = ReferenceChecker {
            model,
            check_type,
            fn_name: tcx.def_path_str(rustc_internal::internal(tcx, fn_def.def_id())),
        };
        // Insert the checks in a new entry block that ends with a `goto` to the old one. The
        // checks take their span from the `goto`, which is set to the span of each argument in
        // turn, so that a failure points at the argument.
        let entry = new_body.blocks()[0].clone();
        let old_entry = new_body.push_raw_bb(entry);
        let mut source = SourceInstruction::Terminator { bb: 0 };
        new_body.replace_statements(&source, vec![]);
        for (arg, references) in arg_references {
            let goto = Terminator {
                kind: TerminatorKind::Goto { target: old_entry },
                source_info: synthetic_source_info(new_body.locals()[arg].span),
            };
            new_body.replace_terminator(&source, goto);
            checker.insert_checks(&mut new_body, &mut source, references);
        }
        new_body.into()
    }

    /// Select any unused closure for body deletion.
    fn mark_unused(&mut self, tcx: TyCtxt, fn_def: FnDef, body: &Body, mode: ContractMode) {
        let contract =
            KaniAttributes::for_def_id(tcx, fn_def.def_id()).contract_attributes().unwrap();
        let recursion_closure = find_closure(tcx, fn_def, body, contract.recursion_check.as_str());
        let check_closure = find_closure(tcx, fn_def, body, contract.checked_with.as_str());
        let replace_closure = find_closure(tcx, fn_def, body, contract.replaced_with.as_str());
        let assert_closure = find_closure(tcx, fn_def, body, contract.asserted_with.as_str());
        match mode {
            ContractMode::Original => {
                // No contract instrumentation needed. Add all closures to the list of unused.
                self.unused_closures.insert(recursion_closure);
                self.unused_closures.insert(check_closure);
                self.unused_closures.insert(replace_closure);
                self.unused_closures.insert(assert_closure);
            }
            ContractMode::RecursiveCheck => {
                self.unused_closures.insert(replace_closure);
                self.unused_closures.insert(check_closure);
                self.unused_closures.insert(assert_closure);
            }
            ContractMode::SimpleCheck => {
                self.unused_closures.insert(replace_closure);
                self.unused_closures.insert(recursion_closure);
                self.unused_closures.insert(assert_closure);
            }
            ContractMode::Replace => {
                self.unused_closures.insert(recursion_closure);
                self.unused_closures.insert(check_closure);
                self.unused_closures.insert(assert_closure);
            }
            ContractMode::Assert => {
                self.unused_closures.insert(recursion_closure);
                self.unused_closures.insert(check_closure);
                self.unused_closures.insert(replace_closure);
            }
        }
    }
}

/// Where a reference is in the arguments of a function, for the failure message.
#[derive(Clone, Debug)]
struct ArgPath {
    /// The index of the argument, starting at 1.
    arg: usize,
    /// The name of the argument, if it has one.
    name: Option<String>,
    /// The projections from the argument to the reference, such as `.0.field[2]`.
    projection: String,
}

impl ArgPath {
    fn project(&self, projection: impl std::fmt::Display) -> ArgPath {
        ArgPath { projection: format!("{}{projection}", self.projection), ..self.clone() }
    }

    fn describe(&self) -> String {
        let ArgPath { arg, name, projection } = self;
        match (name, projection.is_empty()) {
            (Some(name), true) => format!("its reference argument `{name}`"),
            (Some(name), false) => format!("the reference `{name}{projection}` in its arguments"),
            (None, true) => format!("its reference argument {arg}"),
            (None, false) => format!("the reference `{projection}` in its argument {arg}"),
        }
    }
}

/// A reference in the value of an argument, or a choice between the variants of an enum that
/// contain references.
#[derive(Debug)]
enum ArgReference {
    /// The reference at `place`, which `path` names in the failure message.
    Reference { path: ArgPath, place: Place, pointee_ty: Ty },
    /// The references in the variants of the enum at `place`, by the discriminant value of the
    /// variant.
    Variants { place: Place, variants: Vec<(u128, Vec<ArgReference>)> },
}

/// Collect the references in a value of type `ty` at `place`: the value itself if it is a
/// reference, and the references in the fields of structs, tuples, closures and enum variants,
/// and in the elements of arrays. Pointees are not visited, since Miri does not check them by
/// default either, nor are the fields of unions, which need not be valid. References to an
/// `extern type` are skipped, since its size is not known.
fn collect_references(ty: Ty, place: Place, path: ArgPath, out: &mut Vec<ArgReference>) {
    let project = |elem: ProjectionElem| {
        let mut place = place.clone();
        place.projection.push(elem);
        place
    };
    let TyKind::RigidTy(rigid_ty) = ty.kind() else { return };
    match rigid_ty {
        RigidTy::Adt(def, args) => match def.kind() {
            AdtKind::Enum => {
                let mut variants = vec![];
                for variant in def.variants_iter() {
                    let variant_place = project(ProjectionElem::Downcast(variant.idx()));
                    let mut references = vec![];
                    for (idx, field) in variant.fields().into_iter().enumerate() {
                        let field_ty = field.ty_with_args(&args);
                        let mut field_place = variant_place.clone();
                        field_place.projection.push(ProjectionElem::Field(idx, field_ty));
                        let field_path =
                            path.project(format!(".{}.{}", variant.name(), field.name));
                        collect_references(field_ty, field_place, field_path, &mut references);
                    }
                    if !references.is_empty() {
                        let discr = def.discriminant_for_variant(variant.idx()).val;
                        variants.push((discr, references));
                    }
                }
                if !variants.is_empty() {
                    out.push(ArgReference::Variants { place, variants });
                }
            }
            AdtKind::Struct => {
                for (idx, field) in def.variants_iter().flat_map(|v| v.fields()).enumerate() {
                    let field_ty = field.ty_with_args(&args);
                    let field_place = project(ProjectionElem::Field(idx, field_ty));
                    let field_path = path.project(format!(".{}", field.name));
                    collect_references(field_ty, field_place, field_path, out);
                }
            }
            AdtKind::Union => {}
        },
        RigidTy::Array(elem_ty, _) => {
            let Ok(layout) = ty.layout() else { return };
            let FieldsShape::Array { count, .. } = layout.shape().fields else { return };
            for idx in 0..count {
                let elem = ProjectionElem::ConstantIndex {
                    offset: idx,
                    min_length: count,
                    from_end: false,
                };
                let before = out.len();
                collect_references(elem_ty, project(elem), path.project(format!("[{idx}]")), out);
                if out.len() == before {
                    // The elements contain no references.
                    break;
                }
            }
        }
        // A closure is laid out like the tuple of its captured variables, the last of its
        // generic arguments.
        RigidTy::Closure(_, args) => {
            if let Some(GenericArgKind::Type(upvars)) = args.0.last() {
                collect_references(*upvars, place, path, out);
            }
        }
        RigidTy::Ref(_, pointee_ty, _) => {
            if !LayoutOf::new(pointee_ty).has_foreign_tail() {
                out.push(ArgReference::Reference { path, place, pointee_ty });
            }
        }
        RigidTy::Tuple(field_tys) => {
            for (idx, field_ty) in field_tys.into_iter().enumerate() {
                let field_place = project(ProjectionElem::Field(idx, field_ty));
                collect_references(field_ty, field_place, path.project(format!(".{idx}")), out);
            }
        }
        // Values of these types hold no references, except coroutines, which are not visited:
        // the state that they hold depends on where they are suspended.
        RigidTy::Bool
        | RigidTy::Char
        | RigidTy::Coroutine(..)
        | RigidTy::CoroutineClosure(..)
        | RigidTy::CoroutineWitness(..)
        | RigidTy::Dynamic(..)
        | RigidTy::Float(_)
        | RigidTy::FnDef(..)
        | RigidTy::FnPtr(_)
        | RigidTy::Foreign(_)
        | RigidTy::Int(_)
        | RigidTy::Never
        | RigidTy::Pat(..)
        | RigidTy::RawPtr(..)
        | RigidTy::Slice(_)
        | RigidTy::Str
        | RigidTy::Uint(_) => {}
    }
}

/// Insert the checks of the references in the arguments of a function that a harness replaces
/// by its contract, see [FunctionWithContractPass::check_reference_arguments].
struct ReferenceChecker<'a> {
    /// The model that tells whether a pointer may be the value of a reference.
    model: FnDef,
    check_type: &'a CheckType,
    fn_name: String,
}

impl ReferenceChecker<'_> {
    /// Insert the checks of `references` before `source`.
    fn insert_checks(
        &self,
        body: &mut MutableBody,
        source: &mut SourceInstruction,
        references: Vec<ArgReference>,
    ) {
        for reference in references {
            let span = source.span(body.blocks());
            match reference {
                ArgReference::Reference { path, mut place, pointee_ty } => {
                    // `&raw const *reference` keeps the metadata of an unsized pointee.
                    place.projection.push(ProjectionElem::Deref);
                    let ptr = body.insert_assignment(
                        Rvalue::AddressOf(RawPtrKind::Const, place),
                        source,
                        InsertPosition::Before,
                    );
                    let model = Instance::resolve(
                        self.model,
                        &GenericArgs(vec![GenericArgKind::Type(pointee_ty)]),
                    )
                    .unwrap();
                    let valid = body.new_local(Ty::bool_ty(), span, Mutability::Not);
                    body.insert_call(
                        &model,
                        source,
                        InsertPosition::Before,
                        vec![Operand::Move(Place::from(ptr))],
                        Place::from(valid),
                    );
                    let msg = format!(
                        "`{}` is replaced by its contract, so {} must be non-null, aligned and \
                         dereferenceable",
                        self.fn_name,
                        path.describe()
                    );
                    body.insert_check(
                        self.check_type,
                        source,
                        InsertPosition::Before,
                        Some(valid),
                        &msg,
                    );
                }
                ArgReference::Variants { place, variants } => {
                    // Check the references of the variant that the enum holds: split the block
                    // at `source` on the discriminant, into a block for each variant with
                    // references, which then continue where `source` is.
                    let discr = body.insert_assignment(
                        Rvalue::Discriminant(place),
                        source,
                        InsertPosition::Before,
                    );
                    // The switch's targets are filled in once the blocks exist.
                    let switch = Terminator {
                        kind: TerminatorKind::Goto { target: 0 },
                        source_info: synthetic_source_info(span),
                    };
                    let (switch_bb, rest_bb) = body.split_with_terminator(source, switch);
                    let mut targets = vec![];
                    for (value, references) in variants {
                        let variant_bb = body.push_raw_bb(BasicBlock {
                            statements: vec![],
                            terminator: Terminator {
                                kind: TerminatorKind::Goto { target: rest_bb },
                                source_info: synthetic_source_info(span),
                            },
                        });
                        let mut variant_source = SourceInstruction::Terminator { bb: variant_bb };
                        self.insert_checks(body, &mut variant_source, references);
                        targets.push((value, variant_bb));
                    }
                    body.replace_terminator(
                        &SourceInstruction::Terminator { bb: switch_bb },
                        Terminator {
                            kind: TerminatorKind::SwitchInt {
                                discr: Operand::Move(Place::from(discr)),
                                targets: SwitchTargets::new(targets, rest_bb),
                            },
                            source_info: synthetic_source_info(span),
                        },
                    );
                }
            }
        }
    }
}

/// Enumeration that store the value of which implementation should be selected.
///
/// Keep the discriminant values in sync with [kani::internal::mode].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum ContractMode {
    Original = 0,
    RecursiveCheck = 1,
    SimpleCheck = 2,
    Replace = 3,
    Assert = 4,
}

fn find_closure(tcx: TyCtxt, fn_def: FnDef, body: &Body, name: &str) -> ClosureDef {
    body.var_debug_info
        .iter()
        .find_map(|var_info| {
            if var_info.name.as_str() == name {
                let ty = match &var_info.value {
                    VarDebugInfoContents::Place(place) => place.ty(body.locals()).unwrap(),
                    VarDebugInfoContents::Const(const_op) => const_op.ty(),
                };
                if let TyKind::RigidTy(RigidTy::Closure(def, _args)) = ty.kind() {
                    return Some(def);
                }
            }
            None
        })
        .unwrap_or_else(|| {
            tcx.sess.dcx().err(format!(
                "Failed to find contract closure `{name}` in function `{}`",
                fn_def.name()
            ));
            tcx.sess.dcx().abort_if_errors();
            unreachable!()
        })
}

/// Search the call graph rooted at `from` for a path reaching `target`.
///
/// Returns the chain of function names leading to `target` (excluding `target`
/// itself) so the diagnostic can show the user the cycle. `visited` guards
/// against non-terminating traversal of recursive call graphs.
///
/// `target` is a monomorphized instance, and callees are compared against it
/// instance-precisely rather than by `DefId`. A generic function's `Arbitrary`
/// implementation may call a *different* monomorphization of that same generic
/// function; that does not re-enter the replacement instance under check, and
/// the chain may well terminate. Comparing by `DefId` alone would reject such
/// working proofs.
///
/// This is a syntactic walk over monomorphized MIR, so it only follows statically
/// resolvable calls. Calls through function pointers or trait objects are not
/// followed, meaning a cycle routed through them is not detected. That is
/// acceptable here: missing a detection reproduces today's behavior (the hang),
/// while a false positive would reject a working proof.
fn find_call_path(
    tcx: TyCtxt,
    from: &Instance,
    target: &Instance,
    stubs: &Stubs,
    visited: &mut HashSet<Instance>,
) -> Option<Vec<String>> {
    if !visited.insert(*from) {
        return None;
    }
    // Follow the body that FnStubPass will execute, including replacements
    // of Arbitrary implementations used to break constructor cycles.
    let effective = match from.ty().kind() {
        TyKind::RigidTy(RigidTy::FnDef(def, args)) => match stubs.get(&def) {
            Some(replacement) => Instance::resolve(*replacement, &args).ok()?,
            None => *from,
        },
        _ => *from,
    };
    // Diagnostic-only: if the effective function has no body this check can load,
    // stop searching this path; codegen reports it if it is actually reached.
    let body = crate::kani_middle::body_without_tail_calls(tcx, effective)?;

    for bb in body.blocks.iter() {
        let TerminatorKind::Call { func, .. } = &bb.terminator.kind else { continue };
        let Ok(func_ty) = func.ty(body.locals()) else { continue };
        let TyKind::RigidTy(RigidTy::FnDef(callee_def, callee_args)) = func_ty.kind() else {
            continue;
        };
        let Ok(callee) = Instance::resolve(callee_def, &callee_args) else { continue };

        if callee == *target {
            return Some(vec![from.name()]);
        }

        if let Some(mut path) = find_call_path(tcx, &callee, target, stubs, visited) {
            path.insert(0, from.name());
            return Some(path);
        }
    }
    None
}

/// Check if a function with `#[kani::recursion]` is involved in mutual recursion.
///
/// Scans the function's MIR body for calls to other functions that also have
/// `#[kani::recursion]`. For each such callee, checks if the callee's body calls
/// back to the original function (one level of indirection). If so, emits a
/// compilation error because the per-function REENTRY mechanism only handles
/// direct recursion soundly.
///
/// We require both `has_contract()` and `has_recursion()` on the callee because
/// if the callee has a contract but no `#[kani::recursion]`, Kani replaces the
/// callee with its contract abstraction — no mutual recursion occurs.
///
/// Limitations:
/// - Only detects one level of indirection (f→g→f), not deeper chains (f→g→h→f).
///   TODO(#3316): Extend to detect deeper mutual recursion chains.
fn check_mutual_recursion(tcx: TyCtxt, fn_def: FnDef, body: &Body) {
    let fn_name = tcx.def_path_str(rustc_internal::internal(tcx, fn_def.def_id()));

    for bb in body.blocks.iter() {
        let TerminatorKind::Call { func, .. } = &bb.terminator.kind else { continue };
        let Ok(func_ty) = func.ty(body.locals()) else { continue };
        let TyKind::RigidTy(RigidTy::FnDef(callee_def, callee_args)) = func_ty.kind() else {
            continue;
        };

        // Skip direct recursion (that's handled correctly by REENTRY).
        if callee_def.def_id() == fn_def.def_id() {
            continue;
        }

        // Only error when the callee also uses #[kani::recursion] with a contract.
        // If the callee has a contract but no #[kani::recursion], Kani replaces
        // the call with the contract abstraction, so no mutual recursion occurs.
        let callee_attrs = KaniAttributes::for_def_id(tcx, callee_def.def_id());
        if !callee_attrs.has_contract() || !callee_attrs.has_recursion() {
            continue;
        }

        // Check if the callee calls back to us (one level deep).
        let Ok(callee_instance) = Instance::resolve(callee_def, &callee_args) else { continue };
        let Some(callee_body) = crate::kani_middle::checked_body(tcx, callee_instance) else {
            continue;
        };

        for callee_bb in callee_body.blocks.iter() {
            let TerminatorKind::Call { func: callee_func, .. } = &callee_bb.terminator.kind else {
                continue;
            };
            let Ok(callee_func_ty) = callee_func.ty(callee_body.locals()) else { continue };
            let TyKind::RigidTy(RigidTy::FnDef(transitive_def, _)) = callee_func_ty.kind() else {
                continue;
            };

            if transitive_def.def_id() == fn_def.def_id() {
                let callee_name =
                    tcx.def_path_str(rustc_internal::internal(tcx, callee_def.def_id()));
                let span = rustc_internal::internal(tcx, bb.terminator.source_info.span);
                tcx.dcx().span_err(
                    span,
                    format!(
                        "`#[kani::recursion]` is used on `{fn_name}`, which calls \
                         `{callee_name}` that calls back to `{fn_name}`. \
                         Mutual recursion is not supported by contract verification \
                         and produces unsound results. Only direct recursion \
                         (a function calling itself) is handled correctly."
                    ),
                );
                break; // One error per callee is enough; continue checking other callees.
            }
        }
    }
}
