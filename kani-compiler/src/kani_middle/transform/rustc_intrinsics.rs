// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
//
//! Module responsible for implementing a few Rust compiler intrinsics.
//!
//! Note that some rustc intrinsics are lowered to MIR instructions. Those can also be handled
//! here.

use crate::args::BackendOption;
use crate::intrinsics::Intrinsic;
use crate::kani_middle::codegen_units::Stubs;
use crate::kani_middle::kani_functions::{KaniFunction, KaniModel};
use crate::kani_middle::transform::body::{
    InsertPosition, MutMirVisitor, MutableBody, SourceInstruction,
};
use crate::kani_middle::transform::{TransformPass, TransformationType};
use crate::kani_queries::QueryDb;
use rustc_attr_ir::lang_items::LangItem;
use rustc_middle::ty::TyCtxt;
use rustc_public::mir::mono::Instance;
use rustc_public::mir::{
    BasicBlockIdx, BinOp, Body, ConstOperand, LocalDecl, Mutability, Operand, Rvalue,
    StatementKind, Terminator, TerminatorKind,
};
use rustc_public::rustc_internal;
use rustc_public::ty::{
    FnDef, GenericArgKind, GenericArgs, IntTy, MirConst, RigidTy, Span, Ty, TyKind, UintTy,
};
use std::collections::HashMap;
use tracing::debug;

/// Generate the body for a few Kani intrinsics.
#[derive(Debug, Clone)]
pub struct RustcIntrinsicsPass {
    /// Used to cache FnDef lookups for intrinsics models.
    models: HashMap<KaniModel, FnDef>,
    /// The enabled user stubs, which take precedence over Kani's own models.
    stubs: Stubs,
    /// Lower native assertion failures only for GOTO, which hooks `PanicStub`.
    lower_assert_failures: bool,
}

impl TransformPass for RustcIntrinsicsPass {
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

    /// Transform the function body by inserting checks one-by-one.
    /// For every unsafe dereference or a transmute operation, we check all values are valid.
    fn transform(&mut self, tcx: TyCtxt, body: Body, instance: Instance) -> (bool, Body) {
        debug!(function=?instance.name(), "transform");

        let mut new_body = MutableBody::from(body);
        let mut visitor = ReplaceIntrinsicCallVisitor {
            models: &self.models,
            stubs: &self.stubs,
            locals: new_body.locals().to_vec(),
            tcx,
            lower_assert_failures: self.lower_assert_failures,
            changed: false,
        };
        visitor.visit_body(&mut new_body);
        let changed = self.replace_lowered_intrinsics(tcx, &mut new_body);
        let checked = self.check_swap_nonoverlapping(tcx, &mut new_body);
        (visitor.changed || changed || checked, new_body.into())
    }
}

fn is_panic_function(tcx: &TyCtxt, def_id: rustc_public::DefId) -> bool {
    let def_id = rustc_internal::internal(*tcx, def_id);
    Some(def_id) == tcx.lang_items().panic_fn()
        || tcx.is_lang_item(def_id, LangItem::PanicDisplay)
        || Some(def_id) == tcx.lang_items().panic_fmt()
        || Some(def_id) == tcx.lang_items().begin_panic_fn()
}

/// Static diagnostics for the assertion failure entries alongside `panic_fmt`.
fn core_assert_failure_message(tcx: TyCtxt, def_id: rustc_public::DefId) -> Option<&'static str> {
    let def_id = rustc_internal::internal(tcx, def_id);
    let panic_fmt = tcx.lang_items().panic_fmt()?;
    if def_id.krate != panic_fmt.krate || tcx.opt_parent(def_id) != tcx.opt_parent(panic_fmt) {
        return None;
    }
    match tcx.opt_item_name(def_id)?.as_str() {
        "assert_failed" | "assert_failed_inner" => Some("assertion failed"),
        "assert_matches_failed" => Some("pattern assertion failed"),
        _ => None,
    }
}

/// The Kani model of `def_id` if it is one of the `core::fmt::Formatter` helpers that
/// `derive(Debug)` calls and that look up names with `memchr` (see the models in `kani_core`).
fn fmt_derive_helper_model(tcx: &TyCtxt, def_id: rustc_public::DefId) -> Option<KaniModel> {
    let def_id = rustc_internal::internal(*tcx, def_id);
    let impl_id = tcx.impl_of_assoc(def_id)?;
    let self_ty = tcx.type_of(impl_id).instantiate_identity().skip_normalization();
    let rustc_middle::ty::Adt(adt, _) = self_ty.kind() else { return None };
    if tcx.get_diagnostic_item(rustc_span::Symbol::intern("Formatter")) != Some(adt.did()) {
        return None;
    }
    match tcx.item_name(def_id).as_str() {
        "debug_struct_fields_finish" => Some(KaniModel::DebugStructFieldsFinish),
        "debug_c_like_enum_write_str" => Some(KaniModel::DebugCLikeEnumWriteStr),
        _ => None,
    }
}

impl RustcIntrinsicsPass {
    pub fn new(queries: &QueryDb, tcx: TyCtxt, stubs: &Stubs) -> Self {
        let models = queries
            .kani_functions()
            .iter()
            .filter_map(|(func, def)| {
                if let KaniFunction::Model(model) = func { Some((*model, *def)) } else { None }
            })
            .collect();
        debug!(?models, "RustcIntrinsicsPass::new");
        let args = queries.args();
        let stubs = if args.stubbing_enabled { stubs.clone() } else { Stubs::new() };
        // Lowering an outer assertion entry would bypass a stub of an inner one.
        let lower_assert_failures = args.backend == BackendOption::CProver
            && !stubs.keys().any(|def| core_assert_failure_message(tcx, def.0).is_some());
        RustcIntrinsicsPass { models, stubs, lower_assert_failures }
    }

    /// This function checks if we need to replace intrinsics that have been lowered.
    fn replace_lowered_intrinsics(&self, tcx: TyCtxt, body: &mut MutableBody) -> bool {
        // Do a reverse iteration on the instructions since we will replace Rvalues by a function
        // call, which will split the basic block.
        let mut changed = false;
        let orig_bbs = body.blocks().len();
        for bb in (0..orig_bbs).rev() {
            let num_stmts = body.blocks()[bb].statements.len();
            for stmt in (0..num_stmts).rev() {
                changed |= self.replace_offset(tcx, body, bb, stmt);
            }
        }
        changed
    }

    /// Check the safety conditions of each call of `ptr::swap_nonoverlapping` before it
    /// (`KaniModel::SwapNonOverlappingCheck`). The standard library checks them only with its UB
    /// checks, and swaps the values byte by byte, which requires no alignment, so nothing else
    /// would. The intrinsic `typed_swap_nonoverlapping`, and so `mem::swap`, swaps through it. A
    /// user stub of the function replaces the call, and the check with it.
    fn check_swap_nonoverlapping(&self, tcx: TyCtxt, body: &mut MutableBody) -> bool {
        let mut changed = false;
        for bb in 0..body.blocks().len() {
            let TerminatorKind::Call { func, args, .. } = &body.blocks()[bb].terminator.kind else {
                continue;
            };
            let TyKind::RigidTy(RigidTy::FnDef(def, generic_args)) =
                func.ty(body.locals()).unwrap().kind()
            else {
                continue;
            };
            let def_id = rustc_internal::internal(tcx, def.0);
            if !tcx
                .is_diagnostic_item(rustc_span::Symbol::intern("ptr_swap_nonoverlapping"), def_id)
                || self.stubs.contains_key(&def)
            {
                continue;
            }
            // The call moves its arguments: the check reads copies of them first.
            let check_args = args
                .iter()
                .map(|arg| match arg {
                    Operand::Move(place) => Operand::Copy(place.clone()),
                    arg => arg.clone(),
                })
                .collect();
            let check = self.models[&KaniModel::SwapNonOverlappingCheck];
            let instance = Instance::resolve(check, &generic_args).unwrap();
            let span = body.blocks()[bb].terminator.source_info.span;
            let unit = body.new_local(Ty::new_tuple(&[]), span, Mutability::Not);
            let mut source = SourceInstruction::Terminator { bb };
            body.insert_call(
                &instance,
                &mut source,
                InsertPosition::Before,
                check_args,
                unit.into(),
            );
            changed = true;
        }
        changed
    }

    /// Replace a lowered offset intrinsic.
    fn replace_offset(
        &self,
        tcx: TyCtxt,
        body: &mut MutableBody,
        bb: BasicBlockIdx,
        stmt: usize,
    ) -> bool {
        let statement = &body.blocks()[bb].statements[stmt];
        let StatementKind::Assign(place, rvalue) = &statement.kind else {
            return false;
        };
        let Rvalue::BinaryOp(BinOp::Offset, op1, op2) = rvalue else { return false };
        let mut source = SourceInstruction::Statement { idx: stmt, bb };

        // Double check input parameters of `offset` operation.
        let offset_ty = op2.ty(body.locals()).unwrap();
        let pointer_ty = op1.ty(body.locals()).unwrap();
        validate_offset(tcx, offset_ty, statement.source_info.span);
        validate_raw_ptr(tcx, pointer_ty, statement.source_info.span);
        tcx.dcx().abort_if_errors();

        let pointee_ty = pointer_ty.kind().builtin_deref(true).unwrap().ty;
        // The model takes the following parameters (PointeeType, PointerType, OffsetType).
        let model = self.models[&KaniModel::Offset];
        let params = vec![
            GenericArgKind::Type(pointee_ty),
            GenericArgKind::Type(pointer_ty),
            GenericArgKind::Type(offset_ty),
        ];
        let instance = Instance::resolve(model, &GenericArgs(params)).unwrap();
        body.insert_call(
            &instance,
            &mut source,
            InsertPosition::After,
            vec![op1.clone(), op2.clone()],
            place.clone(),
        );
        body.remove_stmt(bb, stmt);
        true
    }
}

struct ReplaceIntrinsicCallVisitor<'a, 'tcx> {
    models: &'a HashMap<KaniModel, FnDef>,
    stubs: &'a Stubs,
    locals: Vec<LocalDecl>,
    tcx: TyCtxt<'tcx>,
    lower_assert_failures: bool,
    changed: bool,
}

impl MutMirVisitor for ReplaceIntrinsicCallVisitor<'_, '_> {
    /// Replace the terminator for some rustc's intrinsics.
    ///
    /// In some cases, we replace a function call to a rustc intrinsic by a call to the
    /// corresponding Kani intrinsic.
    ///
    /// Our models are usually augmented by some trait bounds, or they leverage Kani intrinsics to
    /// implement the given semantics.
    ///
    /// Note that we only need to replace function calls since intrinsics must always be called
    /// directly. I.e., no need to handle function pointers.
    fn visit_terminator(&mut self, term: &mut Terminator) {
        if let TerminatorKind::Call { func, args: operands, .. } = &mut term.kind
            && let TyKind::RigidTy(RigidTy::FnDef(def, mut args)) =
                func.ty(&self.locals).unwrap().kind()
        {
            // Cut off assertion formatting before reachability.
            let assertion_message = if self.lower_assert_failures {
                core_assert_failure_message(self.tcx, def.0)
            } else {
                None
            };
            // Get the model we should use to replace this function call, if any.
            let replacement_model = if def.is_intrinsic() {
                let instance = Instance::resolve(def, &args).unwrap();
                let intrinsic = Intrinsic::from_instance(&instance);
                debug!(?intrinsic, "handle_terminator");
                match intrinsic {
                    Intrinsic::AlignOfVal => self.models[&KaniModel::AlignOfVal],
                    Intrinsic::SizeOfVal => self.models[&KaniModel::SizeOfVal],
                    Intrinsic::PtrOffsetFrom => self.models[&KaniModel::PtrOffsetFrom],
                    Intrinsic::PtrOffsetFromUnsigned => {
                        self.models[&KaniModel::PtrOffsetFromUnsigned]
                    }
                    // The rest is handled in codegen.
                    _ => {
                        return self.super_terminator(term);
                    }
                }
            } else if is_panic_function(&self.tcx, def.0) || assertion_message.is_some() {
                if let Some(message) = assertion_message {
                    // The stub takes a string for its diagnostic. GOTO still evaluates
                    // the original operands after it and before emitting the property.
                    operands.insert(
                        0,
                        Operand::Constant(ConstOperand {
                            span: term.source_info.span,
                            user_ty: None,
                            const_: MirConst::from_str(message),
                        }),
                    );
                }
                // PanicStub is non-generic, including when it replaces `begin_panic::<M>`.
                args.0.clear();
                self.models[&KaniModel::PanicStub]
            } else if let Some(model) = fmt_derive_helper_model(&self.tcx, def.0)
                // A user stub of the helper replaces its body (`FnStubPass`); redirecting the
                // call to the model would bypass it.
                && !self.stubs.contains_key(&def)
            {
                // The models are free functions with no generic parameters, while the
                // `Formatter` methods they replace have (erased) lifetime parameters.
                let new_instance =
                    Instance::resolve(self.models[&model], &GenericArgs(vec![])).unwrap();
                let literal = MirConst::try_new_zero_sized(new_instance.ty()).unwrap();
                let span = term.source_info.span;
                *func = Operand::Constant(ConstOperand { span, user_ty: None, const_: literal });
                self.changed = true;
                return self.super_terminator(term);
            } else {
                return self.super_terminator(term);
            };

            let new_instance = Instance::resolve(replacement_model, &args).unwrap();

            // Construct the wrapper types needed to insert our resolved model [Instance]
            // back into the MIR as an operand.
            let literal = MirConst::try_new_zero_sized(new_instance.ty()).unwrap();
            let span = term.source_info.span;
            let new_func = ConstOperand { span, user_ty: None, const_: literal };
            *func = Operand::Constant(new_func);
            self.changed = true;
        }
        self.super_terminator(term);
    }
}

/// Validate whether the offset type is valid, i.e., `isize` or `usize`.
///
/// This will emit an error if the type is wrong but not abort.
/// Invoke `tcx.dcx().abort_if_errors()` to abort execution.
fn validate_offset(tcx: TyCtxt, offset_ty: Ty, span: Span) {
    if !matches!(
        offset_ty.kind(),
        TyKind::RigidTy(RigidTy::Int(IntTy::Isize)) | TyKind::RigidTy(RigidTy::Uint(UintTy::Usize))
    ) {
        tcx.dcx().span_err(
            rustc_internal::internal(tcx, span),
            format!("Expected `isize` or `usize` for offset type. Found `{offset_ty}` instead"),
        );
    }
}

/// Validate that we have a raw pointer otherwise emit an error.
///
/// This will emit an error if the type is wrong but not abort.
/// Invoke `tcx.dcx().abort_if_errors()` to abort execution.
fn validate_raw_ptr(tcx: TyCtxt, ptr_ty: Ty, span: Span) {
    let pointer_ty_kind = ptr_ty.kind();
    if !pointer_ty_kind.is_raw_ptr() {
        tcx.dcx().span_err(
            rustc_internal::internal(tcx, span),
            format!("Expected raw pointer for pointer type. Found `{ptr_ty}` instead"),
        );
    }
}
