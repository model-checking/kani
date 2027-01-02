// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
//! This module contains code related to the MIR-to-MIR pass to enable contracts.
use crate::args::{BackendOption, ReachabilityType};
use crate::kani_middle::abi::LayoutOf;
use crate::kani_middle::attributes::KaniAttributes;
use crate::kani_middle::codegen_units::{CodegenUnit, Stubs, args_satisfy_predicates};
use crate::kani_middle::kani_functions::{KaniFunction, KaniHook, KaniIntrinsic, KaniModel};
use crate::kani_middle::transform::body::{
    CheckType, InsertPosition, MutableBody, SourceInstruction, synthetic_source_info,
};
use crate::kani_middle::transform::stubs::{ExternFnStubPass, FnStubPass};
use crate::kani_middle::transform::{TransformPass, TransformationType};
use crate::kani_queries::QueryDb;
use cbmc::{InternString, InternedString};
use rustc_middle::ty::TyCtxt;
use rustc_public::abi::{FieldsShape, ValueRepr};
use rustc_public::mir::mono::{Instance, MonoItem};
use rustc_public::mir::{
    AggregateKind, BasicBlock, BasicBlockIdx, BinOp, Body, CastKind, ConstOperand, Mutability,
    Operand, Place, ProjectionElem, RawPtrKind, Rvalue, SwitchTargets, Terminator, TerminatorKind,
    VarDebugInfoContents, WithRetag,
};
use rustc_public::rustc_internal;
use rustc_public::ty::{
    AdtKind, ClosureDef, FnDef, GenericArgKind, GenericArgs, MirConst, RigidTy, Span, Ty, TyKind,
    TypeAndMut, UintTy,
};
use rustc_public::{CrateDef, CrateDefType};
use rustc_span::Symbol;
use std::collections::{HashMap, HashSet, VecDeque};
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
            kani_any_raw: contract_any_raw(queries, kani_fns),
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
                    match any_modifies_generator(*instance_args.0[0].expect_ty()) {
                        AnyModifiesGenerator::Raw => generator = any_raw,
                        AnyModifiesGenerator::RawTuple(fields) => {
                            raw_returns.push((bb_idx, destination.clone(), target, fields));
                            continue;
                        }
                        AnyModifiesGenerator::Arbitrary => {}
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

fn contract_any_raw(queries: &QueryDb, kani_fns: &HashMap<KaniFunction, FnDef>) -> Option<FnDef> {
    kani_fns.get(&KaniHook::AnyRaw.into()).copied().filter(|_| match queries.args().backend {
        #[cfg(feature = "cprover")]
        BackendOption::CProver => true,
        #[cfg(feature = "llbc")]
        BackendOption::Llbc => false,
    })
}

fn is_thin_raw_pointer(ty: Ty) -> bool {
    matches!(ty.kind(), TyKind::RigidTy(RigidTy::RawPtr(..)))
        && ty.layout().is_ok_and(|layout| matches!(layout.shape().value_repr, ValueRepr::Scalar(_)))
}

/// How [`AnyModifiesPass`] generates a value of a type for `any_modifies`, when `any_raw` is
/// available. The missing-`Arbitrary` check of recursive contracts uses the same rule, so that it
/// only reports the types that need `kani::Arbitrary`.
enum AnyModifiesGenerator {
    /// With `kani::any`, which needs `kani::Arbitrary`.
    Arbitrary,
    /// With `any_raw`: a thin raw pointer.
    Raw,
    /// With `any_raw` for each field: a non-empty tuple of thin raw pointers.
    RawTuple(Vec<Ty>),
}

fn any_modifies_generator(ty: Ty) -> AnyModifiesGenerator {
    if is_thin_raw_pointer(ty) {
        AnyModifiesGenerator::Raw
    } else if let TyKind::RigidTy(RigidTy::Tuple(fields)) = ty.kind()
        && !fields.is_empty()
        && fields.iter().copied().all(is_thin_raw_pointer)
    {
        AnyModifiesGenerator::RawTuple(fields)
    } else {
        AnyModifiesGenerator::Arbitrary
    }
}

/// This pass will transform functions annotated with contracts based on the harness configuration.
///
/// Functions with contract will always follow the same structure:
///
/// ```ignore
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
///
/// For the function under contract verification, the mode is chosen at run time by
/// `kani::internal::contract_check_mode`: the first call checks the contract, and a call that
/// re-enters the same instance while the check is in progress uses the contract replacement
/// (induction) if the compiler found a call path back to the instance. Otherwise the re-entry
/// fails verification as an unsupported construct. See [`Self::check_modes`].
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
    /// Keyed by closure instance: instances of a generic function may use different closures
    /// (for example, the replacement of a recursive instance but not of an acyclic one).
    unused_closures: HashSet<Instance>,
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
    /// Cache of the `ContractCheckModeModel` function that picks the mode of a call to the
    /// function under contract verification.
    contract_check_mode_fn: Option<FnDef>,
    /// Cache of the `RunContractCheckModel` function used to run the check closure.
    run_contract_check_fn: Option<FnDef>,
    /// The identifier of each instance of the function under contract verification, used by
    /// `contract_check_mode` to tell a re-entry from a call to another instance.
    checked_instances: HashMap<Instance, usize>,
    /// The check closures of the function under contract verification.
    check_closures: HashSet<ClosureDef>,
    /// The check that fails verification when the function under contract verification
    /// re-enters itself through a recursion that Kani did not detect at compile time.
    unsupported_check: Option<CheckType>,
    /// The check that fails verification when the harness starts a second check of the
    /// function under contract verification, or a check that the instrumentation does not
    /// enforce.
    contract_instance_check: Option<CheckType>,
    /// Cache of the `IsEnforcedContractInstanceHook` function, which tells whether its caller is
    /// the instance whose frame the instrumentation enforces.
    is_enforced_fn: Option<FnDef>,
    /// Cache of the `any_modifies` and `write_any` intrinsics, which the contract replacement
    /// uses to havoc the return value and the `modifies` targets.
    kani_any_modifies: Option<FnDef>,
    kani_write_any: Option<FnDef>,
    /// Whether `AnyModifiesPass` generates thin raw pointers without `kani::Arbitrary`.
    any_raw_available: bool,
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
                    let closures = ContractClosures::find(tcx, *def, &body);
                    if mode == ContractMode::SimpleCheck {
                        let (reentry, nested) = self.check_modes(tcx, *def, instance, &closures);
                        self.mark_unused_check(&closures, reentry, nested);
                        let new_body = self.set_check_mode(tcx, body, instance, reentry, nested);
                        return (true, new_body);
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
                    self.mark_unused(&closures, mode);
                    let mut new_body = self.set_mode(tcx, body, mode);
                    if mode == ContractMode::Replace {
                        new_body = self.check_reference_arguments(tcx, *def, new_body);
                    }
                    (true, new_body)
                } else if KaniAttributes::for_instance(tcx, instance).fn_marker()
                    == Some(Symbol::intern("kani_register_contract"))
                {
                    // The check closure of the function under verification also marks the end
                    // of the check when it returns.
                    let is_check = args.0.get(1).is_some_and(|arg| {
                        matches!(arg.ty().map(|ty| ty.kind()),
                            Some(TyKind::RigidTy(RigidTy::Closure(def, _)))
                                if self.check_closures.contains(&def))
                    });
                    let run_fn =
                        if is_check { self.run_contract_check_fn } else { self.run_contract_fn };
                    let run = Instance::resolve(run_fn.unwrap(), args).unwrap();
                    (true, run.body().unwrap())
                } else {
                    // Not a contract annotated function
                    (false, body)
                }
            }
            RigidTy::Closure(..) => {
                if self.unused_closures.contains(&instance) {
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
            // Each call to `queries.kani_functions()` checks every entry of the map (see
            // `validate_kani_functions`), and this constructor runs for every codegen unit, with
            // or without contracts. So look the map up once.
            let kani_fns = queries.kani_functions();
            let kani_fn = |function: KaniFunction| kani_fns.get(&function).copied();
            let check_instance = |hook: KaniHook| {
                Instance::resolve(kani_fns[&hook.into()], &GenericArgs(vec![])).unwrap()
            };
            let run_contract_fn = kani_fn(KaniModel::RunContract.into());
            assert!(run_contract_fn.is_some(), "Failed to find Kani run contract function");
            let in_clause_fn = kani_fn(KaniModel::InContractClause.into());
            assert!(in_clause_fn.is_some(), "Failed to find Kani in-contract-clause function");
            FunctionWithContractPass {
                check_fn,
                replace_fns,
                stubs: unit.stubs.clone(),
                assert_contracts: !queries.args().no_assert_contracts,
                unused_closures: Default::default(),
                run_contract_fn,
                in_clause_fn,
                kani_any: kani_fn(KaniModel::Any.into()),
                arbitrary_cycle_checked: Default::default(),
                contract_check_mode_fn: kani_fn(KaniModel::ContractCheckMode.into()),
                run_contract_check_fn: kani_fn(KaniModel::RunContractCheck.into()),
                checked_instances: Default::default(),
                check_closures: Default::default(),
                // As `CheckType::new_unsupported_check_assert_assume_false` and
                // `CheckType::new_safety_check_assert_no_assume`, without another lookup.
                unsupported_check: Some(CheckType::UnsupportedCheck(check_instance(
                    KaniHook::UnsupportedCheck,
                ))),
                contract_instance_check: Some(CheckType::SafetyCheckNoAssume(check_instance(
                    KaniHook::SafetyCheckNoAssume,
                ))),
                is_enforced_fn: kani_fn(KaniHook::IsEnforcedContractInstance.into()),
                kani_any_modifies: kani_fn(KaniIntrinsic::AnyModifies.into()),
                kani_write_any: kani_fn(KaniIntrinsic::WriteAny.into()),
                any_raw_available: contract_any_raw(queries, kani_fns).is_some(),
                is_dereferenceable_ref: kani_fn(KaniModel::IsDereferenceableRef.into()),
                // As `CheckType::new_safety_check_assert_assume`, without another lookup.
                safety_check: Some(CheckType::SafetyCheck(check_instance(KaniHook::SafetyCheck))),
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
    ///        kani::internal::REPLACE => {
    ///            let closure = |/*args*/|{ /*body*/};
    ///            kani_register_contract(closure) // ** Replace this call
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
        let (mut mode_call, ret, target) = find_mode_call(tcx, &new_body);

        let span = mode_call.span(new_body.blocks());
        let mode_const = new_body.new_uint_operand(mode as _, UintTy::U8, span);
        if matches!(mode, ContractMode::SimpleCheck | ContractMode::Assert) {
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
    ///
    /// The function under contract verification gets `SimpleCheck`, and [`Self::check_modes`]
    /// picks the modes of its re-entries and of its nested calls.
    fn contract_mode(&self, tcx: TyCtxt, fn_def: FnDef) -> Option<ContractMode> {
        let kani_attributes = KaniAttributes::for_def_id(tcx, fn_def.def_id());
        kani_attributes.has_contract().then(|| {
            if self.check_fn == Some(fn_def) {
                ContractMode::SimpleCheck
            } else if self.replace_fns.contains(&fn_def) {
                ContractMode::Replace
            } else if self.assert_contracts {
                ContractMode::Assert
            } else {
                ContractMode::Original
            }
        })
    }

    /// The modes of the calls to `instance`, an instance of the function under contract
    /// verification, that happen while its contract check is in progress.
    ///
    /// Returns `(reentry, nested)`. `reentry` is the mode of a call to `instance` itself, and
    /// `nested` the mode of a call to another instance of the same function (for example
    /// `f::<u16>` called by `f::<u8>`).
    ///
    /// A call to another instance is handled like a call to any other function with a
    /// contract: Kani asserts its contract around its body, unless contracts are not asserted.
    /// Its contract is not assumed, since this harness does not check it (see #5017).
    ///
    /// A re-entry uses the contract replacement, so that the contract is verified by
    /// induction (the rule for recursive procedures): the check of the body may assume that
    /// recursive calls satisfy the contract. Kani compiles the replacement if
    /// [`find_reentry_path`] finds a call path from `instance` back to itself. Otherwise, a
    /// re-entry is a recursion that the call-graph search does not see, such as a call through
    /// a function pointer created by the harness, and it fails verification as an unsupported
    /// construct (see [`Self::set_check_mode`]). It must not reach the check closure, which would
    /// assume the contract's precondition (see #5016). The deprecated `#[kani::recursion]`
    /// attribute has no effect.
    ///
    /// The replacement havocs the return value and the `modifies` targets, so it needs them
    /// to implement `kani::Arbitrary`. Kani only keeps it when it may be used, so contracts of
    /// functions that are not recursive do not need `kani::Arbitrary`. If the function is
    /// recursive and a havocked type does not implement `kani::Arbitrary`, Kani reports an error
    /// (see [`Self::report_missing_arbitrary`]).
    fn check_modes(
        &self,
        tcx: TyCtxt,
        fn_def: FnDef,
        instance: Instance,
        closures: &ContractClosures,
    ) -> (ContractMode, ContractMode) {
        let nested =
            if self.assert_contracts { ContractMode::Assert } else { ContractMode::Original };
        let path = find_reentry_path(tcx, instance, &self.stubs);
        debug!(?path, "check_modes: call path back to the function under verification");
        let reentry = if path.is_some() {
            if self.report_missing_arbitrary(tcx, fn_def, closures.replace) {
                // Compilation fails. Do not keep the replacement, so that `AnyModifiesPass`
                // does not report the same types again.
                nested
            } else {
                ContractMode::Replace
            }
        } else {
            // TODO: detect a recursion through a function pointer or a trait object that is
            // created outside the code that `instance` reaches (#5335).
            ContractMode::UndetectedRecursion
        };
        debug!(?instance, ?reentry, ?nested, "check_modes");
        (reentry, nested)
    }

    /// Report an error for each value that the contract replacement in `body` (the body of an
    /// instance of `fn_def`) havocs with `kani::any()`, and whose type does not implement
    /// `kani::Arbitrary`. Returns whether it reported an error.
    ///
    /// Mirrors the rewrites of `AnyModifiesPass`: `any_modifies::<T>` (the return value) and
    /// `write_any::<T>` (a `modifies` target) need `T: Arbitrary`, or `E: Arbitrary` for a
    /// slice `[E]`, except for thin raw pointers when Kani generates them with `any_raw`, and for
    /// `str`. Each error points at the contract clause that havocs the value: the `modifies`
    /// clause of a target, or the contract for the return value.
    fn report_missing_arbitrary(&self, tcx: TyCtxt, fn_def: FnDef, replace: Instance) -> bool {
        let Some(kani_any) = self.kani_any else { return false };
        let Some(replace_body) = crate::kani_middle::body_without_tail_calls(tcx, replace) else {
            return false;
        };
        let fn_name = tcx.def_path_str(rustc_internal::internal(tcx, fn_def.def_id()));
        let mut reported = false;
        for bb in &replace_body.blocks {
            let TerminatorKind::Call { func, .. } = &bb.terminator.kind else { continue };
            let Ok(func_ty) = func.ty(replace_body.locals()) else { continue };
            let TyKind::RigidTy(RigidTy::FnDef(def, args)) = func_ty.kind() else { continue };
            let Some(ty) = args.0.first().and_then(|arg| arg.ty().copied()) else { continue };
            let (havocked_ty, havocked) = if Some(def) == self.kani_any_modifies {
                if self.any_raw_available
                    && !matches!(any_modifies_generator(ty), AnyModifiesGenerator::Arbitrary)
                {
                    continue;
                }
                (ty, Havocked::ReturnValue)
            } else if Some(def) == self.kani_write_any {
                match ty.kind() {
                    TyKind::RigidTy(RigidTy::Slice(elem)) => (elem, Havocked::ModifiesTarget),
                    TyKind::RigidTy(RigidTy::Str) => continue,
                    _ => (ty, Havocked::ModifiesTarget),
                }
            } else {
                continue;
            };
            let any_args = GenericArgs(vec![GenericArgKind::Type(havocked_ty)]);
            if !args_satisfy_predicates(tcx, kani_any, &any_args) {
                report_recursive_missing_arbitrary(
                    tcx,
                    &fn_name,
                    bb.terminator.source_info.span,
                    havocked_ty,
                    havocked,
                );
                reported = true;
            }
        }
        reported
    }

    /// Set the mode of an instance of the function under contract verification.
    ///
    /// Replace the call to `kani_contract_mode` by a call to
    /// `kani::internal::contract_check_mode(id, reentry, nested, enforced)`, which returns
    /// `SIMPLE_CHECK` for the call that starts the check, `reentry` for a re-entry, `nested`
    /// for a call to another instance, and `ORIGINAL` while evaluating a contract clause.
    ///
    /// Codegen picks the instance whose frame the instrumentation enforces after this pass (see
    /// `check_contract_instance`), so `enforced` is the result of a hook that codegen resolves.
    /// A call that would start a second check, after the first one ended, returns
    /// [`ContractMode::SecondCheck`], and a first check of an instance that is not enforced
    /// returns [`ContractMode::UnenforcedCheck`]. Such a call fails a check, and then checks the
    /// contract like the first call, as the instrumentation does for a second call to the
    /// checked instance:
    ///
    /// ```ignore
    ///    let enforced = kani::is_enforced_contract_instance();
    ///    let kani_contract_mode =
    ///        kani::internal::contract_check_mode(id, reentry, nested, enforced);
    ///    if kani_contract_mode == SECOND_CHECK || kani_contract_mode == UNENFORCED_CHECK {
    ///        kani_contract_mode = SIMPLE_CHECK;
    ///        kani::assert(false, "...");
    ///    }
    /// ```
    ///
    /// If `reentry` is [`ContractMode::UndetectedRecursion`], Kani did not compile the contract
    /// replacement, so a re-entry fails verification with an unsupported-construct check:
    ///
    /// ```ignore
    ///    if kani_contract_mode == UNDETECTED_RECURSION {
    ///        kani::unsupported("...");
    ///    }
    /// ```
    fn set_check_mode(
        &mut self,
        tcx: TyCtxt,
        body: Body,
        instance: Instance,
        reentry: ContractMode,
        nested: ContractMode,
    ) -> Body {
        let next_id = self.checked_instances.len() + 1;
        let id = *self.checked_instances.entry(instance).or_insert(next_id);
        debug!(?instance, id, ?reentry, ?nested, "set_check_mode");
        let mut new_body = MutableBody::from(body);
        let (mut mode_call, ret, target) = find_mode_call(tcx, &new_body);
        let span = mode_call.span(new_body.blocks());
        self.insert_check_mode_call(&mut new_body, &mut mode_call, &ret, id, reentry, nested);

        let fn_name = tcx.def_path_str(rustc_internal::internal(tcx, instance.def.def_id()));
        let instance_name = instance.trimmed_name();
        let mut branches = vec![
            (
                ContractMode::SecondCheck as u128,
                self.failing_check_block(
                    &mut new_body,
                    &ret,
                    target,
                    span,
                    &second_check_msg(&fn_name),
                ),
            ),
            (
                ContractMode::UnenforcedCheck as u128,
                self.failing_check_block(
                    &mut new_body,
                    &ret,
                    target,
                    span,
                    &unenforced_check_msg(&instance_name, &fn_name),
                ),
            ),
        ];
        if reentry == ContractMode::UndetectedRecursion {
            branches.push((
                ContractMode::UndetectedRecursion as u128,
                self.undetected_recursion_block(&mut new_body, target, span, &fn_name),
            ));
        }
        let kind = TerminatorKind::SwitchInt {
            discr: Operand::Copy(ret),
            targets: SwitchTargets::new(branches, target),
        };
        new_body.replace_terminator(
            &mode_call,
            Terminator { kind, source_info: synthetic_source_info(span) },
        );
        new_body.into()
    }

    /// Insert, before `mode_call`, the call to `is_enforced_contract_instance` and the call
    /// `ret = contract_check_mode(id, reentry, nested, enforced)`.
    fn insert_check_mode_call(
        &self,
        body: &mut MutableBody,
        mode_call: &mut SourceInstruction,
        ret: &Place,
        id: usize,
        reentry: ContractMode,
        nested: ContractMode,
    ) {
        let span = mode_call.span(body.blocks());
        // Whether this is the instance whose frame the instrumentation enforces, which Kani only
        // knows when it generates the code.
        let enforced = body.new_local(Ty::bool_ty(), span, Mutability::Not);
        let is_enforced =
            Instance::resolve(self.is_enforced_fn.unwrap(), &GenericArgs(vec![])).unwrap();
        body.insert_call(
            &is_enforced,
            mode_call,
            InsertPosition::Before,
            vec![],
            Place::from(enforced),
        );
        let args = vec![
            body.new_uint_operand(id as _, UintTy::Usize, span),
            body.new_uint_operand(reentry as _, UintTy::U8, span),
            body.new_uint_operand(nested as _, UintTy::U8, span),
            Operand::Move(Place::from(enforced)),
        ];
        let check_mode =
            Instance::resolve(self.contract_check_mode_fn.unwrap(), &GenericArgs(vec![])).unwrap();
        body.insert_call(&check_mode, mode_call, InsertPosition::Before, args, ret.clone());
    }

    /// A block that fails the contract instance check with `msg`, sets `ret` to `SIMPLE_CHECK`,
    /// and jumps to `target`: a check that the instrumentation does not enforce fails, and then
    /// runs as a check.
    fn failing_check_block(
        &self,
        body: &mut MutableBody,
        ret: &Place,
        target: BasicBlockIdx,
        span: Span,
        msg: &str,
    ) -> BasicBlockIdx {
        let failing_bb = goto_block(body, target, span);
        let mut failing = SourceInstruction::Terminator { bb: failing_bb };
        let simple_check = body.new_uint_operand(ContractMode::SimpleCheck as _, UintTy::U8, span);
        body.assign_to(
            ret.clone(),
            Rvalue::Use(simple_check, WithRetag::No),
            &mut failing,
            InsertPosition::Before,
        );
        let fail = body.insert_assignment(
            Rvalue::Use(
                Operand::Constant(ConstOperand {
                    span,
                    user_ty: None,
                    const_: MirConst::from_bool(false),
                }),
                WithRetag::No,
            ),
            &mut failing,
            InsertPosition::Before,
        );
        body.insert_check(
            self.contract_instance_check.as_ref().unwrap(),
            &mut failing,
            InsertPosition::Before,
            Some(fail),
            msg,
        );
        failing_bb
    }

    /// A block that fails an unsupported-construct check for a recursion of `fn_name` that Kani
    /// did not detect at compile time, and then jumps to `target`.
    fn undetected_recursion_block(
        &self,
        body: &mut MutableBody,
        target: BasicBlockIdx,
        span: Span,
        fn_name: &str,
    ) -> BasicBlockIdx {
        let undetected_bb = goto_block(body, target, span);
        body.insert_check(
            self.unsupported_check.as_ref().unwrap(),
            &mut SourceInstruction::Terminator { bb: undetected_bb },
            InsertPosition::Before,
            None,
            &undetected_recursion_msg(fn_name),
        );
        undetected_bb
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
    fn mark_unused(&mut self, closures: &ContractClosures, mode: ContractMode) {
        let ContractClosures {
            check: check_closure,
            replace: replace_closure,
            assert: assert_closure,
        } = *closures;
        match mode {
            ContractMode::Original => {
                // No contract instrumentation needed. Add all closures to the list of unused.
                self.unused_closures.insert(check_closure);
                self.unused_closures.insert(replace_closure);
                self.unused_closures.insert(assert_closure);
            }
            ContractMode::SimpleCheck => {
                self.unused_closures.insert(replace_closure);
                self.unused_closures.insert(assert_closure);
            }
            ContractMode::Replace => {
                self.unused_closures.insert(check_closure);
                self.unused_closures.insert(assert_closure);
            }
            ContractMode::Assert => {
                self.unused_closures.insert(check_closure);
                self.unused_closures.insert(replace_closure);
            }
            ContractMode::UndetectedRecursion
            | ContractMode::SecondCheck
            | ContractMode::UnenforcedCheck => {
                unreachable!("only a call to the function under verification has this mode")
            }
        }
    }

    /// Select the unused closures of the function under contract verification, given the
    /// modes of its re-entries and nested calls (see [`Self::check_modes`]), and record its check
    /// closure.
    fn mark_unused_check(
        &mut self,
        closures: &ContractClosures,
        reentry: ContractMode,
        nested: ContractMode,
    ) {
        let ContractClosures {
            check: check_closure,
            replace: replace_closure,
            assert: assert_closure,
        } = *closures;
        let TyKind::RigidTy(RigidTy::Closure(check_def, _)) = check_closure.ty().kind() else {
            unreachable!("the check closure is a closure")
        };
        self.check_closures.insert(check_def);
        if reentry != ContractMode::Replace {
            self.unused_closures.insert(replace_closure);
        }
        if reentry != ContractMode::Assert && nested != ContractMode::Assert {
            self.unused_closures.insert(assert_closure);
        }
    }
}

/// An empty block that jumps to `target`.
fn goto_block(body: &mut MutableBody, target: BasicBlockIdx, span: Span) -> BasicBlockIdx {
    body.push_raw_bb(BasicBlock {
        statements: vec![],
        terminator: Terminator {
            kind: TerminatorKind::Goto { target },
            source_info: synthetic_source_info(span),
        },
    })
}

/// The message of the check that fails when the harness starts a second contract check of
/// `fn_name` ([`ContractMode::SecondCheck`]).
fn second_check_msg(fn_name: &str) -> String {
    format!(
        "The harness calls `{fn_name}` again after the contract check of an earlier call ended, \
         directly or through a function pointer or a trait object. Kani checks the contract of \
         only one call to `{fn_name}` per harness, and it may not check the `modifies` clause of \
         another call"
    )
}

/// The message of the check that fails when the first contract check of the harness starts on
/// `instance`, which is not the instance of `fn_name` whose frame Kani enforces
/// ([`ContractMode::UnenforcedCheck`]).
fn unenforced_check_msg(instance: &str, fn_name: &str) -> String {
    format!(
        "`{instance}` is not the instance of `{fn_name}` whose `modifies` clause Kani enforces in \
         this harness; see https://model-checking.github.io/kani/reference/experimental/contracts.html#generic-functions"
    )
}

/// The message of the unsupported-construct check that fails when `fn_name` re-enters itself
/// through a recursion that Kani did not detect at compile time
/// ([`ContractMode::UndetectedRecursion`]).
fn undetected_recursion_msg(fn_name: &str) -> String {
    format!(
        "Kani could not detect at compile time that `{fn_name}` is recursive, so it cannot check \
         the contract of `{fn_name}` by induction. A recursion that Kani does not detect at \
         compile time, such as a call through a function pointer or a trait object created \
         outside of `{fn_name}`, is not currently supported by Kani"
    )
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
                        let variant_bb = goto_block(body, rest_bb, span);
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
/// Keep the discriminant values in sync with [`kani::internal::mode`]. The value 1 (the removed
/// `RECURSION_CHECK`) is unused: re-entries of the function under contract verification are
/// dispatched by `kani::internal::contract_check_mode`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum ContractMode {
    Original = 0,
    SimpleCheck = 2,
    Replace = 3,
    Assert = 4,
    /// Not a mode of the contract macros: the mode of a re-entry of the function under
    /// contract verification that Kani did not detect at compile time, which fails
    /// verification (see [`FunctionWithContractPass::set_check_mode`]).
    UndetectedRecursion = 5,
    /// Not a mode of the contract macros: the mode of a call to the function under contract
    /// verification that would start a second contract check, after the first one ended. It
    /// fails verification, and then checks the contract (see
    /// [`FunctionWithContractPass::set_check_mode`]).
    SecondCheck = 6,
    /// Not a mode of the contract macros: the mode of a call to an instance of the function
    /// under contract verification that starts the first check of the harness, but whose
    /// `modifies` clause the instrumentation does not enforce. It fails verification, and then
    /// checks the contract (see [`FunctionWithContractPass::set_check_mode`]).
    UnenforcedCheck = 7,
}

/// A value that a contract replacement havocs.
#[derive(Clone, Copy)]
enum Havocked {
    ModifiesTarget,
    ReturnValue,
}

/// Report that the contract of `fn_name`, a recursive function, cannot havoc a value of type
/// `ty`, because `ty` does not implement `kani::Arbitrary`. `span` is the contract clause that
/// havocs the value.
fn report_recursive_missing_arbitrary(
    tcx: TyCtxt,
    fn_name: &str,
    span: Span,
    ty: Ty,
    havocked: Havocked,
) {
    let (this, every) = match havocked {
        Havocked::ModifiesTarget => ("this `modifies` target", "each `modifies` target"),
        Havocked::ReturnValue => ("the return value", "the return value"),
    };
    tcx.dcx()
        .struct_span_err(
            rustc_internal::internal(tcx, span),
            format!(
                "`{ty}` doesn't implement `kani::Arbitrary`, which the contract of `{fn_name}` \
                 needs to havoc {this}"
            ),
        )
        .with_note(format!(
            "`{fn_name}` is recursive: to check its contract by induction, Kani replaces the \
             recursive calls with the contract, which havocs {every} with `kani::any()` and \
             requires `kani::Arbitrary`"
        ))
        .emit();
}

/// The instance of the closure named `name` in `body`, if any.
fn closure_instance(body: &Body, name: &str) -> Option<Instance> {
    body.var_debug_info.iter().find_map(|var_info| {
        if var_info.name.as_str() != name {
            return None;
        }
        let ty = match &var_info.value {
            VarDebugInfoContents::Place(place) => place.ty(body.locals()).ok()?,
            VarDebugInfoContents::Const(const_op) => const_op.ty(),
        };
        let TyKind::RigidTy(RigidTy::Closure(def, args)) = ty.kind() else { return None };
        Instance::resolve(FnDef(def.def_id()), &args).ok()
    })
}

/// Find the call to `kani_contract_mode` in a function with contract. Returns the call, its
/// destination, and its target.
fn find_mode_call(tcx: TyCtxt, body: &MutableBody) -> (SourceInstruction, Place, usize) {
    body.blocks()
        .iter()
        .enumerate()
        .find_map(|(bb_idx, bb)| {
            if let TerminatorKind::Call { func, target, destination, .. } = &bb.terminator.kind {
                let (callee, _) = func.ty(body.locals()).unwrap().kind().fn_def()?;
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
        .unwrap()
}

/// The contract closures of a function with a contract, found once in its body.
#[derive(Clone, Copy)]
struct ContractClosures {
    check: Instance,
    replace: Instance,
    assert: Instance,
}

impl ContractClosures {
    fn find(tcx: TyCtxt, fn_def: FnDef, body: &Body) -> Self {
        let contract =
            KaniAttributes::for_def_id(tcx, fn_def.def_id()).contract_attributes().unwrap();
        ContractClosures {
            check: find_closure(tcx, fn_def, body, contract.checked_with.as_str()),
            replace: find_closure(tcx, fn_def, body, contract.replaced_with.as_str()),
            assert: find_closure(tcx, fn_def, body, contract.asserted_with.as_str()),
        }
    }
}

/// The instance of the closure named `name` in `body`, the body of an instance of `fn_def`.
fn find_closure(tcx: TyCtxt, fn_def: FnDef, body: &Body, name: &str) -> Instance {
    closure_instance(body, name).unwrap_or_else(|| {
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

/// Search the call graph for a path from `instance` back to `instance`, that is, whether
/// `instance` may re-enter itself.
///
/// Returns the functions on the path, starting with `instance`, for debugging.
///
/// The search follows the edges of reachability analysis (see
/// [`crate::kani_middle::reachability::collect_body_items`]): direct calls, including calls to
/// closures; functions and closures that become function pointers; and the methods of the
/// vtables that a body creates. A function pointer or a trait object is followed from where it
/// is created, so a recursion through one that is created by the harness, or by any other code
/// that `instance` does not reach, is not found. Such a recursion fails verification when it
/// happens (see [`FunctionWithContractPass::check_modes`]). The search follows ordinary stubs and
/// the stubs of extern functions, and the original bodies of functions with contracts, whatever
/// their mode in the harness.
///
/// Callees are compared with `instance` instance-precisely: a call to another
/// monomorphization of the same generic function is not a re-entry (see #5017).
fn find_reentry_path(tcx: TyCtxt, instance: Instance, stubs: &Stubs) -> Option<Vec<String>> {
    let root = MonoItem::Fn(instance);
    // Load each body as reachability analysis does. `FnStubPass` replaces the body of a function
    // that has an ordinary stub by the body of the stub, once `FnStubValidator` checks that the
    // stub is valid for this instantiation (otherwise it reports the error and keeps the body).
    // `ExternFnStubPass` redirects the calls to stubbed extern functions.
    let mut fn_stubs = FnStubPass::new(stubs);
    let mut extern_stubs = ExternFnStubPass::new(stubs);
    // Breadth-first, so that the path we report is a shortest one.
    let mut parents: HashMap<MonoItem, MonoItem> = HashMap::new();
    let mut queue = VecDeque::from([root.clone()]);
    let mut visited = HashSet::from([root.clone()]);
    while let Some(item) = queue.pop_front() {
        let successors = match &item {
            MonoItem::Fn(from) => {
                let Some(body) = crate::kani_middle::body_without_tail_calls(tcx, *from) else {
                    continue;
                };
                let (_, body) = fn_stubs.transform(tcx, body, *from);
                let (_, body) = extern_stubs.transform(tcx, body, *from);
                crate::kani_middle::reachability::collect_body_items(tcx, &body)
            }
            MonoItem::Static(def) => {
                crate::kani_middle::reachability::collect_static_items(tcx, *def)
            }
            MonoItem::GlobalAsm(_) => continue,
        };
        for next in successors {
            if next == root {
                let mut path = vec![item.clone()];
                while let Some(parent) = parents.get(path.last().unwrap()) {
                    path.push(parent.clone());
                }
                path.reverse();
                return Some(
                    path.iter()
                        .map(|item| match item {
                            MonoItem::Fn(instance) => instance.name(),
                            MonoItem::Static(def) => def.name(),
                            MonoItem::GlobalAsm(_) => "<asm>".to_string(),
                        })
                        .collect(),
                );
            }
            if visited.insert(next.clone()) {
                parents.insert(next.clone(), item.clone());
                queue.push_back(next);
            }
        }
    }
    None
}
