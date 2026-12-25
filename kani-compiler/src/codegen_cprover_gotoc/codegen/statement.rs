// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
use super::ty_stable::pointee_type_stable;
use super::typ::FN_RETURN_VOID_VAR_NAME;
use super::typ::TypeExt;
use super::{PropertyClass, bb_label};
use crate::codegen_cprover_gotoc::codegen::function::rustc_public_bridge::region_from_coverage_opaque;
use crate::codegen_cprover_gotoc::context::LoopDecreases;
use crate::codegen_cprover_gotoc::overrides::CLAUSE_DEPTH_SYMBOL;
use crate::codegen_cprover_gotoc::{GotocCtx, VtableCtx};
use crate::kani_middle::kani_functions::{KaniFunction, KaniModel};
use crate::unwrap_or_return_codegen_unimplemented_stmt;
use cbmc::goto_program::{Expr, Location, Stmt, Type};
use rustc_abi::Size;
use rustc_abi::{FieldsShape, Primitive, TagEncoding, Variants};
use rustc_middle::ty::layout::LayoutOf;
use rustc_middle::ty::{List, TypingEnv};
use rustc_public::CrateDef;
use rustc_public::abi::{ArgAbi, FnAbi, PassMode};
use rustc_public::mir::mono::{Instance, InstanceKind};
use rustc_public::mir::{
    AssertMessage, BasicBlockIdx, CopyNonOverlapping, Local, NonDivergingIntrinsic, Operand, Place,
    ProjectionElem, RETURN_LOCAL, Rvalue, Statement, StatementKind, SwitchTargets, Terminator,
    TerminatorKind,
};
use rustc_public::rustc_internal;
use rustc_public::ty::{Abi, RigidTy, Span, Ty, TyKind, VariantIdx};
use tracing::{debug, debug_span, trace};

impl GotocCtx<'_, '_> {
    pub fn ty_to_assign_target(&self, ty: Ty, expr: &Expr) -> Expr {
        match ty.kind() {
            TyKind::RigidTy(RigidTy::Ref(_, unref_ty, _))
            | TyKind::RigidTy(RigidTy::RawPtr(unref_ty, _)) => match unref_ty.kind() {
                TyKind::RigidTy(RigidTy::Slice(slice_ty)) => {
                    let size = slice_ty.layout().unwrap().shape().size.bytes();
                    self.codegen_object_upto(
                        expr.clone().member("data", &self.symbol_table),
                        expr.clone()
                            .member("len", &self.symbol_table)
                            .mul(Expr::size_constant(size.try_into().unwrap(), &self.symbol_table)),
                    )
                }
                _ => expr.clone().dereference(),
            },
            _ => expr.clone().dereference(),
        }
    }

    /// Generate the assigns target `__CPROVER_object_upto(ptr, size)` for the `size` bytes
    /// starting at `ptr`.
    ///
    /// CBMC requires the pointer of such a target to be null or writable up to `size` bytes,
    /// even when `size` is zero. The data pointer of an empty slice is often dangling (e.g., the
    /// one of an empty `Vec`), which CBMC does not consider writable. A zero-sized target covers
    /// no memory, so we use a null pointer for it instead: CBMC neither havocs a null target nor
    /// allows writes through it.
    pub fn codegen_object_upto(&self, ptr: Expr, size: Expr) -> Expr {
        let void_ptr = Type::empty().to_pointer();
        let effective_ptr =
            size.clone().is_zero().ternary(void_ptr.null(), ptr.cast_to(void_ptr.clone()));
        Expr::symbol_expression(
            "__CPROVER_object_upto",
            Type::code(
                vec![
                    void_ptr.as_parameter(None, Some("ptr".into())),
                    Type::size_t().as_parameter(None, Some("size".into())),
                ],
                Type::empty(),
            ),
        )
        .call(vec![effective_ptr, size])
    }

    /// The assigns targets of a loop modifies clause, given the right-hand side of its binding:
    /// a tuple of pointers to the targets (see `loop_modifies_binding` in `kani_macros`), or a
    /// reference to a local of zero size for an empty clause.
    pub fn rvalue_to_assign_targets(&mut self, rvalue: &Rvalue, location: Location) -> Vec<Expr> {
        match rvalue {
            // Generate each operand on its own, rather than the tuple: the fields of the
            // generated tuple are in the order of its layout, which can differ from the order of
            // the operands.
            Rvalue::Aggregate(_agg_kind, operands) => operands
                .iter()
                .filter_map(|operand| {
                    let operand_ty = self.operand_ty_stable(operand);
                    // Do not emit an assigns target for a pointer to a ZST. Havocking a
                    // zero-sized location is a no-op (a ZST has a single inhabitant and
                    // occupies zero bytes), so dropping it preserves soundness, while
                    // keeping it makes CBMC abort with `l2_rename_rvalues case 'struct'
                    // not handled` when the target is a zero-sized struct (e.g. a
                    // capture-free closure). This mirrors the function-contract handling
                    // in `codegen_modifies_target`.
                    if pointee_type_stable(operand_ty).is_some_and(|ty| self.is_zst_stable(ty)) {
                        return None;
                    }
                    let expr = self.codegen_operand_stable(operand);
                    Some(self.ty_to_assign_target(operand_ty, &expr))
                })
                .collect(),
            // A single target. Like above, a pointer to a ZST is not a target, and neither is
            // the reference to a local of zero size of an empty clause.
            _ => {
                let rvalue_ty = self.rvalue_ty_stable(rvalue);
                if self.is_zst_stable(rvalue_ty)
                    || pointee_type_stable(rvalue_ty).is_some_and(|ty| self.is_zst_stable(ty))
                {
                    vec![]
                } else {
                    let assigns = self.codegen_rvalue_stable(rvalue, location);
                    vec![self.ty_to_assign_target(rvalue_ty, &assigns)]
                }
            }
        }
    }

    /// Whether `stmt` contains at least one dereference and every dereference
    /// in it is a load of a by-reference closure capture in a contract-clause
    /// closure (see [crate::codegen_cprover_gotoc::context::CurrentFnCtx::is_capture_ref_local]).
    /// For such statements pointer-validity checks are vacuous by construction.
    ///
    /// This is deliberately conservative: any dereference that is not
    /// *directly* a capture load — including further dereferences of the
    /// captured value performed by the user-written clause expression — makes
    /// this function return `false`, keeping full checking in place.
    fn stmt_derefs_only_capture_refs(&self, stmt: &Statement) -> bool {
        if !self.current_fn().has_capture_ref_locals() {
            return false;
        }
        let StatementKind::Assign(lhs, rhs) = &stmt.kind else {
            return false;
        };
        let mut places: Vec<&Place> = vec![lhs];
        collect_rvalue_places(rhs, &mut places);
        let mut has_deref = false;
        for place in places {
            for (idx, elem) in place.projection.iter().enumerate() {
                if matches!(elem, ProjectionElem::Deref) {
                    // After the `Derefer` MIR pass, `Deref` only appears as the
                    // first projection element; treat anything else as unknown.
                    if idx == 0 && self.current_fn().is_capture_ref_local(place.local) {
                        has_deref = true;
                    } else {
                        return false;
                    }
                }
            }
        }
        has_deref
    }

    /// Whether `local` is the binding of a `#[kani::loop_decreases]` clause (see `loop_decreases`
    /// in `kani_macros`).
    fn is_loop_decreases_binding(&self, local: Local) -> bool {
        self.current_fn().local_name(local).is_some_and(|name| name == "kani_loop_decreases")
    }

    /// Whether CBMC can evaluate `rvalue`, the right-hand side of the binding of a decreases
    /// clause, before and after each iteration of the loop: it must only read user variables and
    /// arguments, and not temporaries, whose values are computed before the loop. A constant is
    /// not evaluated at each iteration either.
    fn is_live_loop_decreases_measure(&self, rvalue: &Rvalue) -> bool {
        let mut places = vec![];
        collect_rvalue_places(rvalue, &mut places);
        if places.is_empty() {
            return false;
        }
        let arg_count = self.current_fn().arg_count();
        places.iter().all(|place| {
            let index_locals = place.projection.iter().filter_map(|elem| match elem {
                ProjectionElem::Index(local) => Some(*local),
                _ => None,
            });
            std::iter::once(place.local)
                .chain(index_locals)
                .all(|local| (1..=arg_count).contains(&local) || self.is_user_variable(&local))
        })
    }

    /// Record `measure` as the measure of the decreases clause with binding `binding`, which is
    /// attached to the first loop head generated after it (see `codegen_block`). If the measure
    /// is `computed_once`, before the loop, the decreases check fails.
    fn record_loop_decreases(
        &mut self,
        binding: Local,
        measure: Expr,
        computed_once: bool,
        span: Span,
    ) {
        let decreases = LoopDecreases { binding, measure, computed_once, span };
        let pending = self.current_fn_mut().loop_decreases_mut().pending.replace(decreases);
        match pending {
            Some(pending) if pending.binding == binding => {
                // Another assignment of the same binding: report it once.
                if computed_once && !pending.computed_once {
                    self.report_loop_decreases_computed_once(span);
                }
            }
            pending => {
                if let Some(pending) = pending {
                    self.report_ignored_loop_decreases(pending.span);
                }
                if computed_once {
                    self.report_loop_decreases_computed_once(span);
                }
            }
        }
    }

    /// Warn that the measure of the decreases clause with the binding at `span` is computed once,
    /// before the loop, so that the decreases check fails.
    fn report_loop_decreases_computed_once(&self, span: Span) {
        let msg = "the measure of this `#[kani::loop_decreases]` clause is computed once, before \
                   the loop, so the decreases check will fail even if the measure decreases";
        self.tcx
            .dcx()
            .struct_span_warn(rustc_internal::internal(self.tcx, span), msg)
            .with_note(
                "Kani evaluates a measure at each iteration of the loop only if it reads \
                 variables directly (e.g. `x`, `s.field` or `*p`). Other measures, such as \
                 arithmetic with overflow checks, casts, indexing, function calls, `if` \
                 expressions and constants, are computed before the loop.",
            )
            .with_note("see https://github.com/model-checking/kani/issues/4585")
            .emit();
    }

    /// Warn that the decreases clause with the binding at `span` is ignored, since loop contracts
    /// are not enabled.
    fn report_loop_decreases_without_loop_contracts(&self, span: Span) {
        let msg = "found `#[kani::loop_decreases]` without `-Z loop-contracts`. The decreases \
                   clause will be ignored.";
        self.tcx.dcx().span_warn(rustc_internal::internal(self.tcx, span), msg);
    }

    /// Warn that the decreases clause with the binding at `span` is not attached to a loop.
    pub fn report_ignored_loop_decreases(&self, span: Span) {
        let msg = "found `#[kani::loop_decreases]` that is not attached to a loop with \
                   `#[kani::loop_invariant]`. The decreases clause will be ignored.";
        self.tcx.dcx().span_warn(rustc_internal::internal(self.tcx, span), msg);
    }

    /// Generate Goto-C for MIR [Statement]s.
    /// This does not cover all possible "statements" because MIR distinguishes between ordinary
    /// statements and [Terminator]s, which can exclusively appear at the end of a basic block.
    ///
    /// See [GotocCtx::codegen_terminator] for those.
    pub fn codegen_statement(&mut self, stmt: &Statement) -> Stmt {
        let _trace_span = debug_span!("CodegenStatement", statement = ?stmt).entered();
        debug!(?stmt, kind=?stmt.kind, "handling_statement");
        let location = if self.stmt_derefs_only_capture_refs(stmt) {
            // Every dereference in this statement only loads a by-reference
            // closure capture of a contract-clause closure, which is valid by
            // construction (see `CurrentFnCtx::is_capture_ref_local`), so tell
            // CBMC not to generate pointer-validity checks for it.
            self.codegen_span_stable_with_pragmas(stmt.source_info.span, &["disable:pointer-check"])
        } else {
            self.codegen_span_stable(stmt.source_info.span)
        };
        self.current_stmt_loc = location;
        match &stmt.kind {
            StatementKind::Assign(lhs, rhs) => {
                let lty = self.place_ty_stable(lhs);
                let rty = self.rvalue_ty_stable(rhs);
                let instance = self.current_fn().instance_stable();
                if lhs.projection.is_empty()
                    && let Some(register_fn) =
                        self.transformer.loop_of_modifies_binding(instance, lhs.local)
                {
                    // The binding of the loop modifies clause of the loop that the loop contract
                    // pass determined (see `LoopContractPass::find_loop_modifies_bindings`).
                    // Record the clause for that loop, even if no target is left (e.g. an empty
                    // clause, or only targets of zero size).
                    let assigns = self.rvalue_to_assign_targets(rhs, location);
                    self.loop_modifies.insert((instance, register_fn), assigns);
                    return Stmt::skip(location);
                }
                if self.is_loop_decreases_binding(lhs.local) {
                    if !self
                        .queries
                        .args()
                        .unstable_features
                        .iter()
                        .any(|arg| arg == "loop-contracts")
                    {
                        self.report_loop_decreases_without_loop_contracts(stmt.source_info.span);
                        return Stmt::skip(location);
                    }
                    let pending_binding =
                        self.current_fn().loop_decreases().pending.as_ref().map(|d| d.binding);
                    if pending_binding != Some(lhs.local)
                        && self.is_live_loop_decreases_measure(rhs)
                    {
                        // CBMC evaluates the right-hand side of the binding before and after each
                        // iteration of the loop.
                        let measure = self.codegen_rvalue_stable(rhs, location);
                        let span = stmt.source_info.span;
                        self.record_loop_decreases(lhs.local, measure, false, span);
                        return Stmt::skip(location);
                    }
                    // The right-hand side is a constant or reads values computed before the loop
                    // (e.g. a temporary holding the result of checked arithmetic), or the binding
                    // is assigned more than once (e.g. the measure is an `if` expression). Use the
                    // value of the binding as the measure instead, and assign it below. Since that
                    // value does not change in the loop, the decreases check fails.
                    let measure = self.codegen_local(lhs.local, location);
                    self.record_loop_decreases(lhs.local, measure, true, stmt.source_info.span);
                }
                // we ignore assignment for all zero size types
                if self.is_zst_stable(lty) {
                    Stmt::skip(location)
                } else if lty.kind().is_fn_ptr() && rty.kind().is_fn() && !rty.kind().is_fn_ptr() {
                    // implicit address of a function pointer, e.g.
                    // let fp: fn() -> i32 = foo;
                    // where the reference is implicit.
                    unwrap_or_return_codegen_unimplemented_stmt!(
                        self,
                        self.codegen_place_stable(lhs, location)
                    )
                    .goto_expr
                    .assign(self.codegen_rvalue_stable(rhs, location).address_of(), location)
                } else if rty.kind().is_bool() {
                    unwrap_or_return_codegen_unimplemented_stmt!(
                        self,
                        self.codegen_place_stable(lhs, location)
                    )
                    .goto_expr
                    .assign(
                        self.codegen_rvalue_stable(rhs, location).cast_to(Type::c_bool()),
                        location,
                    )
                } else {
                    unwrap_or_return_codegen_unimplemented_stmt!(
                        self,
                        self.codegen_place_stable(lhs, location)
                    )
                    .goto_expr
                    .assign(self.codegen_rvalue_stable(rhs, location), location)
                }
            }
            StatementKind::SetDiscriminant { place, variant_index } => {
                let dest_ty = self.place_ty_stable(place);
                let dest_expr = unwrap_or_return_codegen_unimplemented_stmt!(
                    self,
                    self.codegen_place_stable(place, location)
                )
                .goto_expr;
                self.codegen_set_discriminant(dest_ty, dest_expr, *variant_index, location)
            }
            // StorageLive and StorageDead are modelled via CBMC's internal means of detecting
            // accesses to dangling pointers, which uses demonic non-determinism. That is, CBMC
            // non-deterministically chooses a single object's address to be tracked in a
            // pointer-typed global instrumentation variable __CPROVER_dead_object. Any dereference
            // entails a check that the pointer being dereferenced is not equal to the pointer held
            // in __CPROVER_dead_object. We use this to bridge the difference between Rust and MIR
            // semantics as follows:
            //
            // 1. (At the time of writing) MIR declares all function-local variables at function
            //    scope, irrespective of the scope/block that Rust code originally used.
            // 2. In MIR, StorageLive and StorageDead markers are inserted at the beginning and end
            //    of the Rust block to record the Rust-level lifetime of the object.
            // 3. We translate MIR declarations into GOTO declarations, implying that we will have
            //    a single object per function for a local variable, even when Rust had a variable
            //    declared in a sub-scope of the function where said scope was entered multiple
            //    times (e.g., a loop body).
            // 4. To enable detection of use of dangling pointers, we now use
            //    __CPROVER_dead_object, unless the address of the local object is never taken
            //    (implying that there cannot be a use of a dangling pointer with respect to said
            //    object). We update __CPROVER_dead_object as follows:
            //    * StorageLive is set to NULL when __CPROVER_dead_object pointed to the object
            //    (re-)entering scope, or else is left unchanged.
            //    * StorageDead non-deterministically updates (or leaves unchanged)
            //    __CPROVER_dead_object to point to the object going out of scope. (This is the
            //    same update approach as used within CBMC.)
            //
            // This approach will also work when there are multiple occurrences of StorageLive (or
            // StorageDead) on a path, or across control-flow branches, and even when StorageDead
            // occurs without a preceding StorageLive.
            StatementKind::StorageLive(var_id) => {
                if !self.current_fn().is_address_taken_local(*var_id) {
                    Stmt::skip(location)
                } else {
                    let global_dead_object = cbmc::global_dead_object(&self.symbol_table);
                    Stmt::assign(
                        global_dead_object.clone(),
                        global_dead_object
                            .clone()
                            .eq(self
                                .codegen_local(*var_id, location)
                                .address_of()
                                .cast_to(global_dead_object.typ().clone()))
                            .ternary(global_dead_object.typ().null(), global_dead_object),
                        location,
                    )
                }
            }
            StatementKind::StorageDead(var_id) => {
                if !self.current_fn().is_address_taken_local(*var_id) {
                    Stmt::skip(location)
                } else {
                    let global_dead_object = cbmc::global_dead_object(&self.symbol_table);
                    Stmt::assign(
                        global_dead_object.clone(),
                        Type::bool().nondet().ternary(
                            self.codegen_local(*var_id, location)
                                .address_of()
                                .cast_to(global_dead_object.typ().clone()),
                            global_dead_object,
                        ),
                        location,
                    )
                }
            }
            // `StorageAlloc` (rust-lang/rust#163335) gives a live but unallocated local its storage.
            // Locals are only live but unallocated with `-Zmir-move-elimination`, which Kani does
            // not use, so the local already has its storage.
            StatementKind::StorageAlloc(_) => Stmt::skip(location),
            StatementKind::Intrinsic(NonDivergingIntrinsic::CopyNonOverlapping(
                CopyNonOverlapping { src, dst, count },
            )) => {
                let operands = [src, dst, count];
                // Pack the operands and their types, then call `codegen_copy`
                let fargs =
                    operands.iter().map(|op| self.codegen_operand_stable(op)).collect::<Vec<_>>();
                let farg_types = operands.map(|op| self.operand_ty_stable(op));
                self.codegen_copy("copy_nonoverlapping", true, fargs, &farg_types, None, location)
            }
            // https://doc.rust-lang.org/beta/nightly-rustc/rustc_middle/mir/enum.NonDivergingIntrinsic.html#variant.Assume
            // Informs the optimizer that a condition is always true.
            // If the condition is false, the behavior is undefined.
            StatementKind::Intrinsic(NonDivergingIntrinsic::Assume(op)) => {
                let cond = self.codegen_operand_stable(op).cast_to(Type::bool());
                self.codegen_assert_assume(
                    cond,
                    PropertyClass::Assume,
                    "Rust intrinsic assumption failed",
                    location,
                )
            }
            StatementKind::Coverage(coverage_opaque) => {
                let function_name = self.current_fn().readable_name();
                let instance = self.current_fn().instance_stable();
                let counter_data = format!("{coverage_opaque:?} ${function_name}$");
                let maybe_source_region =
                    region_from_coverage_opaque(self.tcx, coverage_opaque, instance);
                if let Some((source_region, file_name)) = maybe_source_region {
                    let coverage_stmt = self.codegen_coverage(
                        &counter_data,
                        stmt.source_info.span,
                        source_region,
                        &file_name,
                    );
                    // TODO: Avoid single-statement blocks when conversion of
                    // standalone statements to the irep format is fixed.
                    // More details in <https://github.com/model-checking/kani/issues/3012>
                    Stmt::block(vec![coverage_stmt], location)
                } else {
                    Stmt::skip(location)
                }
            }
            StatementKind::PlaceMention(_) => todo!(),
            StatementKind::FakeRead(..)
            | StatementKind::AscribeUserType { .. }
            | StatementKind::Nop
            | StatementKind::ConstEvalCounter => Stmt::skip(location),
        }
        .with_location(location)
    }

    /// Generate Goto-c for MIR [Terminator] statements.
    /// Many kinds of seemingly ordinary statements in Rust are "terminators" (i.e. the sort of statement that _ends_ a basic block)
    /// because of the need for unwinding/drop. For instance, function calls.
    ///
    /// See also [`GotocCtx::codegen_statement`] for ordinary [Statement]s.
    pub fn codegen_terminator(&mut self, term: &Terminator) -> Stmt {
        let loc = self.codegen_span_stable(term.source_info.span);
        self.current_stmt_loc = loc;
        let _trace_span = debug_span!("CodegenTerminator", statement = ?term.kind).entered();
        debug!("handling terminator {:?}", term);
        //TODO: Instead of doing location::none(), and updating, just putit in when we make the stmt.
        match &term.kind {
            TerminatorKind::Goto { target } => Stmt::goto(bb_label(*target), loc),
            TerminatorKind::SwitchInt { discr, targets } => {
                self.codegen_switch_int(discr, targets, loc)
            }
            // The following two use `codegen_mimic_unimplemented`
            // because we don't want to raise the warning during compilation.
            // These operations will normally be codegen'd but normally be unreachable
            // since we make use of `-C unwind=abort`.
            TerminatorKind::Resume => self.codegen_mimic_unimplemented(
                "TerminatorKind::Resume",
                loc,
                "https://github.com/model-checking/kani/issues/692",
            ),
            TerminatorKind::Abort => self.codegen_mimic_unimplemented(
                "TerminatorKind::Abort",
                loc,
                "https://github.com/model-checking/kani/issues/692",
            ),
            TerminatorKind::Return => {
                let rty = self.current_fn().instance_stable().fn_abi().unwrap().ret.ty;
                if rty.kind().is_unit() {
                    self.codegen_ret_unit(loc)
                } else {
                    let place = Place::from(RETURN_LOCAL);
                    let place_expr = unwrap_or_return_codegen_unimplemented_stmt!(
                        self,
                        self.codegen_place_stable(&place, loc)
                    )
                    .goto_expr;
                    assert_eq!(rty, self.place_ty_stable(&place), "Unexpected return type");
                    if rty.kind().is_bool() {
                        place_expr.cast_to(Type::c_bool()).ret(loc)
                    } else {
                        place_expr.ret(loc)
                    }
                }
            }
            TerminatorKind::Unreachable => self.codegen_assert_assume_false(
                PropertyClass::Unreachable,
                "unreachable code",
                loc,
            ),
            TerminatorKind::Drop { place, target, unwind: _ } => {
                self.codegen_drop(place, target, loc)
            }
            TerminatorKind::Call { func, args, destination, target, .. } => {
                if self.is_loop_decreases_binding(destination.local) {
                    let span = term.source_info.span;
                    if self
                        .queries
                        .args()
                        .unstable_features
                        .iter()
                        .any(|arg| arg == "loop-contracts")
                    {
                        // The measure of a decreases clause is the result of a call, which is
                        // only computed before the loop. Use the value of the binding as the
                        // measure. Since that value does not change in the loop, the decreases
                        // check fails.
                        let measure =
                            self.codegen_local(destination.local, self.codegen_span_stable(span));
                        self.record_loop_decreases(destination.local, measure, true, span);
                    } else {
                        self.report_loop_decreases_without_loop_contracts(span);
                    }
                }
                self.codegen_funcall(func, args, destination, target, term.source_info.span)
            }
            TerminatorKind::Assert { cond, expected, msg, target, .. } => {
                let cond = {
                    let r = self.codegen_operand_stable(cond);
                    if *expected { r } else { Expr::not(r) }
                };

                // Generate the message to print to the user and property class.
                // For `msg`s with runtime values, replace them with static messages,
                // since that's all that CBMC accepts.
                let (msg, property_class) = match msg {
                    AssertMessage::BoundsCheck { .. } => (
                        "index out of bounds: the length is less than or equal to the given index",
                        PropertyClass::Panic,
                    ),
                    AssertMessage::InvalidEnumConstruction { .. } => (
                        "invalid enum construction: value is not a valid discriminant for this enum",
                        PropertyClass::SafetyCheck,
                    ),
                    AssertMessage::MisalignedPointerDereference { .. } => (
                        "misaligned pointer dereference: address must be a multiple of its type's \
                    alignment",
                        PropertyClass::SafetyCheck,
                    ),
                    // For all other assert kind we can get the static message.
                    AssertMessage::NullPointerDereference
                    | AssertMessage::NullReferenceConstructed => {
                        (msg.description().unwrap(), PropertyClass::SafetyCheck)
                    }
                    AssertMessage::Overflow { .. }
                    | AssertMessage::OverflowNeg { .. }
                    | AssertMessage::DivisionByZero { .. }
                    | AssertMessage::RemainderByZero { .. }
                    | AssertMessage::ResumedAfterReturn { .. }
                    | AssertMessage::ResumedAfterDrop { .. }
                    | AssertMessage::ResumedAfterPanic { .. } => {
                        (msg.description().unwrap(), PropertyClass::Panic)
                    }
                };

                let (msg_str, reach_stmt) =
                    self.codegen_reachability_check(msg.to_owned(), term.source_info.span);

                Stmt::block(
                    vec![
                        reach_stmt,
                        self.codegen_assert_assume(
                            cond.cast_to(Type::bool()),
                            property_class,
                            &msg_str,
                            loc,
                        ),
                        Stmt::goto(bb_label(*target), loc),
                    ],
                    loc,
                )
            }
            TerminatorKind::InlineAsm { .. } => self.codegen_unimplemented_stmt(
                "TerminatorKind::InlineAsm",
                loc,
                "https://github.com/model-checking/kani/issues/2",
            ),
        }
    }

    /// Create a statement that sets the variable discriminant to the value that corresponds to the
    /// variant index.
    pub fn codegen_set_discriminant(
        &mut self,
        dest_ty: Ty,
        dest_expr: Expr,
        variant_index: VariantIdx,
        location: Location,
    ) -> Stmt {
        // this requires place points to an enum type.
        let dest_ty_internal = rustc_internal::internal(self.tcx, dest_ty);
        let variant_index_internal = rustc_internal::internal(self.tcx, variant_index);
        let layout = self.layout_of(dest_ty_internal);
        match &layout.variants {
            Variants::Empty | Variants::Single { .. } => Stmt::skip(location),
            Variants::Multiple { tag, tag_encoding, .. } => match tag_encoding {
                TagEncoding::Direct => {
                    let discr = dest_ty_internal
                        .discriminant_for_variant(self.tcx, variant_index_internal)
                        .unwrap();
                    let discr_t = self.codegen_enum_discr_typ(dest_ty_internal);
                    // The constant created below may not fit into the type.
                    // https://github.com/model-checking/kani/issues/996
                    //
                    // It doesn't matter if the type comes from `self.codegen_enum_discr_typ(pt)`
                    // or `discr.ty`. It looks like something is wrong with `discriminat_for_variant`
                    // because when it tries to codegen `std::cmp::Ordering` (which should produce
                    // discriminant values -1, 0 and 1) it produces values 255, 0 and 1 with i8 types:
                    //
                    // debug!("DISCRIMINANT - val:{:?} ty:{:?}", discr.val, discr.ty);
                    // DISCRIMINANT - val:255 ty:i8
                    // DISCRIMINANT - val:0 ty:i8
                    // DISCRIMINANT - val:1 ty:i8
                    trace!(?discr, ?discr_t, ?dest_ty, "codegen_set_discriminant direct");
                    // The discr.ty doesn't always match the tag type. Explicitly cast if needed.
                    let discr_expr = Expr::int_constant(discr.val, self.codegen_ty(discr.ty))
                        .cast_to(self.codegen_ty(discr_t));
                    self.codegen_discriminant_field(dest_expr, dest_ty).assign(discr_expr, location)
                }
                TagEncoding::Niche { untagged_variant, niche_variants, niche_start } => {
                    if *untagged_variant != variant_index_internal {
                        let offset: Size = match &layout.fields {
                            FieldsShape::Arbitrary { offsets, .. } => {
                                offsets[rustc_abi::FieldIdx::from_usize(0)]
                            }
                            _ => unreachable!("niche encoding must have arbitrary fields"),
                        };
                        let discr_ty = self.codegen_enum_discr_typ(dest_ty_internal);
                        let discr_ty = self.codegen_ty(discr_ty);
                        let niche_value =
                            variant_index_internal.as_u32() - niche_variants.start.as_u32();
                        let niche_value = (niche_value as u128).wrapping_add(*niche_start);
                        trace!(val=?niche_value, typ=?discr_ty, "codegen_set_discriminant niche");
                        let value = if niche_value == 0
                            && matches!(tag.primitive(), Primitive::Pointer(_))
                        {
                            discr_ty.null()
                        } else {
                            Expr::int_constant(niche_value, discr_ty.clone())
                        };
                        self.codegen_get_niche(dest_expr, offset.bytes() as usize, discr_ty)
                            .assign(value, location)
                    } else {
                        Stmt::skip(location)
                    }
                }
            },
        }
    }

    /// A special case handler to codegen `return ();`
    fn codegen_ret_unit(&mut self, loc: Location) -> Stmt {
        let is_file_local = false;
        let ty = self.codegen_ty_unit();
        let var = self.ensure_global_var(FN_RETURN_VOID_VAR_NAME, is_file_local, ty, loc);
        Stmt::ret(Some(var.to_expr()), loc)
    }

    /// Generates Goto-C for MIR [TerminatorKind::Drop] calls. We only handle code _after_ Rust's "drop elaboration"
    /// transformation, so these have a simpler semantics.
    ///
    /// The generated code should invoke the appropriate `drop` function on `place`, then goto `target`.
    ///
    /// TODO: this function doesn't handle unwinding which begins if the destructor panics
    /// <https://github.com/model-checking/kani/issues/221>
    fn codegen_drop(&mut self, place: &Place, target: &BasicBlockIdx, loc: Location) -> Stmt {
        let place_ty = self.place_ty_stable(place);
        let drop_instance = Instance::resolve_drop_in_place(place_ty);
        debug!(?place_ty, ?drop_instance, "codegen_drop");
        // Once upon a time we did a `hook_applies` check here, but we no longer seem to hook drops
        let drop_implementation = match drop_instance.kind {
            InstanceKind::Shim if drop_instance.is_empty_shim() => {
                // We can skip empty DropGlue functions
                Stmt::skip(loc)
            }
            InstanceKind::Shim => {
                // Since the reference is used right away here, no need to inject a check for pointer validity.
                let place_ref = self.codegen_place_ref_stable(place, loc);
                match place_ty.kind() {
                    TyKind::RigidTy(RigidTy::Dynamic(..)) => {
                        // Virtual drop via a vtable lookup.
                        // Pull the drop function off of the fat pointer's vtable pointer
                        let vtable_ref = place_ref.to_owned().member("vtable", &self.symbol_table);
                        let data_ref = place_ref.to_owned().member("data", &self.symbol_table);
                        let vtable = vtable_ref.dereference();
                        let fn_ptr = vtable.member("drop", &self.symbol_table);
                        trace!(?fn_ptr, ?data_ref, "codegen_drop");

                        let call = fn_ptr.dereference().call(vec![data_ref]).as_stmt(loc);
                        if self.vtable_ctx.emit_vtable_restrictions {
                            self.virtual_call_with_restricted_fn_ptr(
                                place_ref.typ().clone(),
                                VtableCtx::drop_index(),
                                call,
                            )
                        } else {
                            call
                        }
                    }
                    _ => {
                        // Non-virtual, direct drop_in_place call
                        assert!(!matches!(drop_instance.kind, InstanceKind::Virtual { .. }));

                        let func = self.codegen_func_expr(drop_instance, loc);
                        // The only argument should be a self reference
                        let args = vec![place_ref];

                        func.call(args).as_stmt(loc)
                    }
                }
            }
            kind => unreachable!(
                "Expected a `InstanceKind::Shim` for `TerminatorKind::Drop`, but found {kind:?}"
            ),
        };
        let goto_target = Stmt::goto(bb_label(*target), loc);
        let block = vec![drop_implementation, goto_target];
        Stmt::block(block, loc)
    }

    /// Generates Goto-C for MIR [TerminatorKind::SwitchInt].
    /// Operand evaluates to an integer;
    /// jump depending on its value to one of the targets, and otherwise fallback to `targets.otherwise()`.
    /// The otherwise value is stores as the last value of targets.
    fn codegen_switch_int(
        &mut self,
        discr: &Operand,
        targets: &SwitchTargets,
        loc: Location,
    ) -> Stmt {
        let v = self.codegen_operand_stable(discr);
        let switch_ty = v.typ().clone();

        // Switches with empty branches should've been eliminated already.
        match targets.len() {
            0 => unreachable!("switches have at least one target"),
            1 => {
                // Trivial switch.
                Stmt::goto(bb_label(targets.otherwise()), loc)
            }
            2 => {
                // Translate to a guarded goto
                let (case, first_target) = targets.branches().next().unwrap();
                Stmt::block(
                    vec![
                        v.eq(Expr::int_constant(case, switch_ty)).if_then_else(
                            Stmt::goto(bb_label(first_target), loc),
                            None,
                            loc,
                        ),
                        Stmt::goto(bb_label(targets.otherwise()), loc),
                    ],
                    loc,
                )
            }
            3.. => {
                let cases = targets
                    .branches()
                    .map(|(c, bb)| {
                        Expr::int_constant(c, switch_ty.clone())
                            .with_location(loc)
                            .switch_case(Stmt::goto(bb_label(bb), loc))
                    })
                    .collect();
                let default = Stmt::goto(bb_label(targets.otherwise()), loc);
                v.switch(cases, Some(default), loc)
            }
        }
    }

    /// As part of **calling** a function (or closure), we may need to un-tuple arguments.
    ///
    /// This function will replace the last `fargs` argument by its un-tupled version.
    ///
    /// Some context: A closure / shim takes two arguments:
    ///     0. a struct (or a pointer to) representing the environment
    ///     1. a tuple containing the parameters (if not empty)
    ///
    /// However, Rust generates a function where the tuple of parameters are flattened
    /// as subsequent parameters.
    ///
    /// See [GotocCtx::ty_needs_untupled_args] for more details.
    fn codegen_untupled_args(&mut self, op: &Operand, args_abi: &[ArgAbi]) -> Vec<Expr> {
        let tuple_ty = self.operand_ty_stable(op);
        let tuple_expr = self.codegen_operand_stable(op);
        let TyKind::RigidTy(RigidTy::Tuple(tupled_args)) = tuple_ty.kind() else { unreachable!() };
        tupled_args
            .iter()
            .enumerate()
            .filter_map(|(idx, arg_ty)| {
                let arg_abi = &args_abi[idx];
                (arg_abi.mode != PassMode::Ignore).then(|| {
                    // Access the tupled parameters through the `member` operation
                    let arg = tuple_expr.clone().member(idx.to_string(), &self.symbol_table);
                    self.codegen_subtype_coercion(arg, *arg_ty, arg_abi.ty)
                })
            })
            .collect()
    }

    /// Because function calls terminate basic blocks, to "end" a function call, we
    /// must jump to the next basic block.
    fn codegen_end_call(&self, target: Option<BasicBlockIdx>, loc: Location) -> Stmt {
        if let Some(next_bb) = target {
            Stmt::goto(bb_label(next_bb), loc)
        } else {
            self.codegen_sanity(Expr::bool_false(), "Unexpected return from Never function", loc)
        }
    }

    /// Generate Goto-C for each argument to a function call.
    ///
    /// N.B. public only because instrinsics use this directly, too.
    pub(crate) fn codegen_funcall_args_for_quantifiers(
        &mut self,
        fn_abi: &FnAbi,
        args: &[Operand],
    ) -> Vec<Expr> {
        let fargs: Vec<Expr> = args
            .iter()
            .enumerate()
            .filter_map(|(i, op)| {
                // Functions that require caller info will have an extra parameter.
                let arg_abi = &fn_abi.args.get(i);
                let ty = self.operand_ty_stable(op);
                if ty.kind().is_bool() {
                    Some(self.codegen_operand_stable(op).cast_to(Type::c_bool()))
                } else if ty.kind().is_closure()
                    || (arg_abi.is_none_or(|abi| abi.mode != PassMode::Ignore))
                {
                    Some(self.codegen_operand_stable(op))
                } else {
                    None
                }
            })
            .collect();
        debug!(?fargs, args_abi=?fn_abi.args, "codegen_funcall_args");
        fargs
    }

    /// Generate Goto-C for each argument to a function call.
    ///
    /// N.B. public only because instrinsics use this directly, too.
    pub(crate) fn codegen_funcall_args(&mut self, fn_abi: &FnAbi, args: &[Operand]) -> Vec<Expr> {
        let fargs: Vec<Expr> = args
            .iter()
            .enumerate()
            .filter_map(|(i, op)| {
                let arg_abi = &fn_abi.args.get(i);
                let ty = self.operand_ty_stable(op);
                if ty.kind().is_bool() {
                    Some(self.codegen_operand_stable(op).cast_to(Type::c_bool()))
                } else if arg_abi.is_none_or(|abi| abi.mode != PassMode::Ignore) {
                    let arg = self.codegen_operand_stable(op);
                    Some(match arg_abi {
                        Some(abi) => self.codegen_subtype_coercion(arg, ty, abi.ty),
                        None => arg,
                    })
                } else {
                    None
                }
            })
            .collect();
        debug!(?fargs, args_abi=?fn_abi.args, "codegen_funcall_args");
        fargs
    }

    /// Reinterpret `expr`, a value of type `src`, as a value of type `dst` if `src` is a subtype
    /// of `dst` that has another goto type. Otherwise, return `expr` as is.
    ///
    /// MIR lets a value be used where a supertype of its type is expected, e.g. a
    /// `Box<for<'a> fn(&'a ())>` where a `Box<fn(&'static ())>` is expected
    /// (https://github.com/model-checking/kani/issues/5427), or a `&B<dyn for<'a> Fn(&'a ())>`
    /// where a `&B<dyn Fn(&'static ())>` is expected
    /// (https://github.com/model-checking/kani/issues/5428). The two types only differ in their
    /// regions, so they have the same layout, but they are different types, and Kani gives them
    /// different goto types, which CBMC does not let one assign or pass for the other. Subtyping
    /// does not change the value, so reinterpret its bytes.
    ///
    /// An unsized value, such as an argument passed by value under `unsized_fn_params`, is
    /// represented by a fat pointer to it, as in [GotocCtx::fn_typ], so it is reinterpreted as the
    /// fat pointer to `dst`.
    pub(crate) fn codegen_subtype_coercion(&mut self, expr: Expr, src: Ty, dst: Ty) -> Expr {
        if src == dst {
            return expr;
        }
        let dst_typ = if self.is_unsized(rustc_internal::internal(self.tcx, dst)) {
            self.codegen_ty_ref_stable(dst)
        } else {
            self.codegen_ty_stable(dst)
        };
        if *expr.typ() == dst_typ
            || !rustc_const_eval::util::sub_types(
                self.tcx,
                TypingEnv::fully_monomorphized(),
                rustc_internal::internal(self.tcx, src),
                rustc_internal::internal(self.tcx, dst),
            )
        {
            return expr;
        }
        expr.transmute_to(dst_typ, &self.symbol_table)
    }

    /// Assign `call`, a call to a function that returns a `ret_ty`, to `place`.
    ///
    /// The type of `place` may be a supertype of `ret_ty` with another goto type, c.f.
    /// [GotocCtx::codegen_subtype_coercion]. Then the result goes through a temporary of the goto
    /// type of `ret_ty`.
    fn codegen_call_to_place(
        &mut self,
        place: &Place,
        call: Expr,
        ret_ty: Ty,
        loc: Location,
    ) -> Stmt {
        let place_ty = self.place_ty_stable(place);
        if place_ty == ret_ty
            || place_ty.kind().is_unit()
            || *call.typ() == self.codegen_ty_stable(place_ty)
        {
            return self.codegen_expr_to_place_stable(place, call, loc);
        }
        let (tmp, decl) = self.decl_temp_variable(call.typ().clone(), None, loc);
        let value = self.codegen_subtype_coercion(tmp.clone(), ret_ty, place_ty);
        Stmt::block(
            vec![decl, tmp.assign(call, loc), self.codegen_expr_to_place_stable(place, value, loc)],
            loc,
        )
    }

    /// Call the models of the clause effect check (`clause_mark_owned`, `clause_write`) only
    /// while a clause is evaluated, so that symex skips the call everywhere else: the depth is a
    /// constant on every path outside of a clause. Other calls are unchanged.
    fn guard_clause_effect_call(&self, instance: Instance, call: Stmt, loc: Location) -> Stmt {
        let is_clause_model = matches!(
            KaniFunction::try_from(instance),
            Ok(KaniFunction::Model(KaniModel::ClauseMarkOwned | KaniModel::ClauseWrite))
        );
        match self.symbol_table.lookup(CLAUSE_DEPTH_SYMBOL) {
            Some(depth) if is_clause_model => {
                let depth = depth.to_expr();
                let zero = Expr::int_constant(0, depth.typ().clone());
                depth.neq(zero).if_then_else(call, None, loc)
            }
            _ => call,
        }
    }

    /// Generates Goto-C for a MIR [TerminatorKind::Call] statement.
    ///
    /// This calls either:
    ///
    /// 1. A statically-known function definition.
    /// 2. A statically-known trait function, which gets a pointer out of a vtable.
    /// 2. A direct function pointer.
    ///
    /// Kani also performs a few alterations:
    ///
    /// 1. Do nothing for "empty drop glue"
    /// 2. If a Kani hook applies, do that instead.
    fn codegen_funcall(
        &mut self,
        func: &Operand,
        args: &[Operand],
        destination: &Place,
        target: &Option<BasicBlockIdx>,
        span: Span,
    ) -> Stmt {
        debug!(?func, ?args, ?destination, ?span, "codegen_funcall");
        let instance_opt = self.get_instance(func);
        if let Some(instance) = instance_opt
            && matches!(instance.kind, InstanceKind::LlvmIntrinsic)
        {
            // An LLVM intrinsic -- an `extern "unadjusted"` declaration whose symbol starts with
            // `llvm.` -- has no Rust body, and rustc refuses to compute a `FnAbi` for one, so we
            // cannot codegen the call or even its arguments. Kani has no model for these either,
            // so report the call as unsupported. As of nightly-2026-08-21 these resolve to their
            // own `InstanceKind`; before that they were foreign items, and this reports the same
            // unsupported-construct check that the FFI shim did, so reaching one still fails
            // verification rather than silently succeeding.
            return self.codegen_unimplemented_stmt(
                &format!("call to LLVM intrinsic `{}`", instance.mangled_name()),
                self.codegen_span_stable(span),
                "https://github.com/model-checking/kani/issues/4770",
            );
        }
        if let Some(instance) = instance_opt
            && matches!(instance.kind, InstanceKind::Intrinsic)
            && crate::intrinsics::uses_kani_model(&instance)
        {
            return self.codegen_funcall_of_intrinsic(
                instance,
                args,
                destination,
                target.map(|bb| bb),
                span,
            );
        }

        let loc = self.codegen_span_stable(span);
        let fn_ty = self.operand_ty_stable(func);
        match fn_ty.kind() {
            fn_def @ TyKind::RigidTy(RigidTy::FnDef(..)) => {
                let instance = instance_opt.unwrap();
                if self.is_unsupported_variadic(instance) {
                    return self.codegen_unimplemented_stmt(
                        "Variadic function with a non-C calling convention",
                        loc,
                        "https://github.com/model-checking/kani/issues/4817",
                    );
                }
                let fn_abi = instance.fn_abi().unwrap();
                let mut fargs = if args.is_empty()
                    || fn_def.fn_sig().unwrap().value.abi != Abi::RustCall
                {
                    let fn_def_name = instance.def.name();
                    if fn_def_name == "kani::internal::kani_forall"
                        || (fn_def_name == "kani::internal::kani_exists")
                    {
                        self.codegen_funcall_args_for_quantifiers(&fn_abi, args)
                    } else {
                        self.codegen_funcall_args(&fn_abi, args)
                    }
                } else {
                    let (untupled, first_args) = args.split_last().unwrap();
                    let mut fargs = self.codegen_funcall_args(&fn_abi, first_args);
                    fargs.append(
                        &mut self.codegen_untupled_args(untupled, &fn_abi.args[first_args.len()..]),
                    );
                    fargs
                };

                if let Some(hk) = self.hooks.hook_applies(self.tcx, instance) {
                    return hk.handle(self, instance, fargs, destination, *target, span);
                }

                let mut stmts: Vec<Stmt> = match instance.kind {
                    // Here an empty drop glue is invoked; we just ignore it.
                    InstanceKind::Shim if instance.is_empty_shim() => {
                        return Stmt::goto(bb_label(target.unwrap()), loc);
                    }
                    // Handle a virtual function call via a vtable lookup
                    InstanceKind::Virtual { idx } => {
                        let self_ty = self.operand_ty_stable(&args[0]);
                        self.codegen_virtual_funcall(
                            self_ty,
                            idx,
                            destination,
                            fn_abi.ret.ty,
                            &mut fargs,
                            loc,
                        )
                    }
                    // Normal, non-virtual function calls
                    InstanceKind::LlvmIntrinsic => {
                        unreachable!(
                            "Kani reports LLVM intrinsic calls as unsupported before codegen"
                        )
                    }
                    InstanceKind::Item | InstanceKind::Intrinsic | InstanceKind::Shim => {
                        // We need to handle FnDef items in a special way because `codegen_operand` compiles them to dummy structs.
                        // (cf. the function documentation)
                        let func_exp = self.codegen_func_expr(instance, loc);
                        if instance.is_foreign_item() {
                            vec![self.codegen_foreign_call(func_exp, fargs, destination, loc)]
                        } else {
                            let call = self.codegen_call_to_place(
                                destination,
                                func_exp.call(fargs),
                                fn_abi.ret.ty,
                                loc,
                            );
                            vec![self.guard_clause_effect_call(instance, call, loc)]
                        }
                    }
                };
                stmts.push(self.codegen_end_call(*target, loc));
                Stmt::block(stmts, loc)
            }
            // Function call through a pointer
            TyKind::RigidTy(RigidTy::FnPtr(fn_sig)) => {
                let abi = fn_sig.value.abi.clone();
                if self.is_unsupported_variadic_fn_ptr(fn_sig.clone()) {
                    return self.codegen_unimplemented_stmt(
                        "Variadic function with a non-C calling convention",
                        loc,
                        "https://github.com/model-checking/kani/issues/4817",
                    );
                }
                let fn_sig_internal = rustc_internal::internal(self.tcx, fn_sig);
                let fn_ptr_abi = rustc_internal::stable(
                    self.tcx
                        .fn_abi_of_fn_ptr(
                            TypingEnv::fully_monomorphized()
                                .as_query_input((fn_sig_internal, List::empty())),
                        )
                        .unwrap(),
                );
                let fargs = self.codegen_funcall_args(&fn_ptr_abi, args);
                let fn_ptr = self.codegen_operand_stable(func);
                // A pointer of the Rust ABI may point to a foreign function. The clause effect
                // check forbids a call through a pointer of a foreign ABI in a clause already.
                let check = if matches!(abi, Abi::Rust | Abi::RustCall | Abi::RustCold) {
                    self.codegen_clause_fn_ptr_check(fn_ptr.clone(), loc)
                } else {
                    None
                };
                let func_expr = fn_ptr.dereference();
                // Actually generate the function call and return.
                let call = self.codegen_call_to_place(
                    destination,
                    func_expr.call(fargs),
                    fn_ptr_abi.ret.ty,
                    loc,
                );
                Stmt::block(
                    check.into_iter().chain([call, self.codegen_end_call(*target, loc)]).collect(),
                    loc,
                )
            }
            x => unreachable!("Function call where the function was of unexpected type: {:?}", x),
        }
    }

    /// Extract a reference to self for virtual method calls.
    ///
    /// See [GotocCtx::codegen_dynamic_function_sig] for more details.
    fn extract_ptr(&self, arg_expr: Expr, arg_ty: Ty) -> Expr {
        // Generate an expression that indexes the pointer.
        let expr = self
            .receiver_data_path(rustc_internal::internal(self.tcx, arg_ty))
            .fold(arg_expr, |curr_expr, (name, _)| curr_expr.member(name, &self.symbol_table));

        trace!(?arg_ty, gotoc_ty=?expr.typ(), gotoc_expr=?expr.value(), "extract_ptr");
        expr
    }

    /// Codegen the dynamic call to a trait method via the fat pointer vtable.
    ///
    /// If the original call was of the form
    /// f(arg0, arg1);
    ///
    /// The new call should be of the form
    /// arg0.vtable->f(arg0.data,arg1);
    ///
    /// For that, we do the following:
    /// 1. Extract the fat pointer out of the first argument.
    /// 2. Obtain the function pointer out of the fat pointer vtable.
    /// 3. Change the first argument to only reference the data pointer (instead of the fat one).
    ///     - When the receiver type is a `struct` we need to build a structure that mirrors
    ///       the original one but uses a thin pointer instead.
    /// 4. Generate the function call.
    fn codegen_virtual_funcall(
        &mut self,
        self_ty: Ty,
        idx: usize,
        place: &Place,
        ret_ty: Ty,
        fargs: &mut [Expr],
        loc: Location,
    ) -> Vec<Stmt> {
        let vtable_field_name = self.vtable_field_name(idx);
        trace!(?self_ty, ?place, ?vtable_field_name, "codegen_virtual_funcall");
        debug!(?fargs, "codegen_virtual_funcall");

        let trait_fat_ptr = self.extract_ptr(fargs[0].clone(), self_ty);
        assert!(
            trait_fat_ptr.typ().is_rust_trait_fat_ptr(&self.symbol_table),
            "Expected fat pointer, but got {:?}",
            trait_fat_ptr.typ()
        );

        let vtable_ref = trait_fat_ptr.to_owned().member("vtable", &self.symbol_table);
        let vtable = vtable_ref.dereference();
        if vtable.typ().lookup_field_type(vtable_field_name, &self.symbol_table).is_none() {
            // rustc can lay out the vtable of a trait object type that it believes can never be
            // constructed without the slots of some methods
            // (https://github.com/rust-lang/rust/issues/164521), so a call can name a slot that the
            // vtable does not have. Fail closed instead of crashing.
            return vec![self.codegen_unimplemented_stmt(
                &format!(
                    "Calling a trait method through slot {idx} of a vtable that has no such slot"
                ),
                loc,
                "https://github.com/model-checking/kani/issues/new/choose",
            )];
        }
        let fn_ptr = vtable.member(vtable_field_name, &self.symbol_table);
        trace!(fn_typ=?fn_ptr.typ(), "codegen_virtual_funcall");

        let data_ptr = trait_fat_ptr.to_owned().member("data", &self.symbol_table);
        let mut ret_stmts = vec![];
        fargs[0] = if self_ty.kind().is_adt() {
            // Generate a temp variable and assign its inner pointer to the fat_ptr.data.
            match fn_ptr.typ() {
                // `box` patterns were removed in nightly-2026-09-22, so match the pointer and
                // then look through it.
                Type::Pointer { typ } => {
                    let Type::Code { parameters, .. } = typ.as_ref() else {
                        unreachable!("Unexpected virtual function type: {:?}", fn_ptr.typ())
                    };
                    let param_typ = parameters.first().unwrap().typ();
                    let (tmp, decl) = self.decl_temp_variable(param_typ.clone(), None, loc);
                    debug!(?tmp,
                        orig=?data_ptr.typ(),
                        "codegen_virtual_funcall");
                    ret_stmts.push(decl);
                    ret_stmts.push(Stmt::assign(
                        self.extract_ptr(tmp.clone(), self_ty),
                        data_ptr,
                        loc,
                    ));
                    tmp
                }
                _ => unreachable!("Unexpected virtual function type: {:?}", fn_ptr.typ()),
            }
        } else {
            // Update the argument from arg0 to arg0.data if arg0 is a fat pointer.
            data_ptr
        };

        // For soundness, add an assertion that the vtable function call is not null.
        // Otherwise, CBMC might treat this as an assume(0) and later user-added assertions
        // could become unreachable.
        let call_is_nonnull = fn_ptr.clone().is_nonnull();
        let assert_msg = format!("Non-null virtual function call for {vtable_field_name:?}");
        let assert_nonnull = self.codegen_sanity(call_is_nonnull, &assert_msg, loc);

        // Virtual function call and corresponding nonnull assertion.
        let call = fn_ptr.dereference().call(fargs.to_vec());
        // The restriction label must be on the call itself, so do not use `codegen_call_to_place`,
        // which may wrap the call in a block.
        let place_ty = self.place_ty_stable(place);
        let (call_stmt, copy_result) = if place_ty == ret_ty
            || place_ty.kind().is_unit()
            || *call.typ() == self.codegen_ty_stable(place_ty)
        {
            (self.codegen_expr_to_place_stable(place, call, loc), None)
        } else {
            let (tmp, decl) = self.decl_temp_variable(call.typ().clone(), None, loc);
            ret_stmts.push(decl);
            let value = self.codegen_subtype_coercion(tmp.clone(), ret_ty, place_ty);
            (tmp.assign(call, loc), Some(self.codegen_expr_to_place_stable(place, value, loc)))
        };
        let call_stmt = if self.vtable_ctx.emit_vtable_restrictions {
            self.virtual_call_with_restricted_fn_ptr(trait_fat_ptr.typ().clone(), idx, call_stmt)
        } else {
            call_stmt
        };
        ret_stmts.push(assert_nonnull);
        ret_stmts.push(call_stmt);
        ret_stmts.extend(copy_result);
        ret_stmts
    }

    /// Generates Goto-C to assign a value to a [Place].
    /// A MIR [Place] is an L-value (i.e. the LHS of an assignment).
    ///
    /// In Kani, we slightly optimize the special case for Unit and don't assign anything.
    pub(crate) fn codegen_expr_to_place_stable(
        &mut self,
        place: &Place,
        expr: Expr,
        loc: Location,
    ) -> Stmt {
        if self.place_ty_stable(place).kind().is_unit() {
            expr.as_stmt(loc)
        } else {
            unwrap_or_return_codegen_unimplemented_stmt!(
                self,
                self.codegen_place_stable(place, loc)
            )
            .goto_expr
            .assign(expr, loc)
        }
    }
}

/// Collect all places appearing in `rvalue` (directly or inside operands).
fn collect_rvalue_places<'a>(rvalue: &'a Rvalue, places: &mut Vec<&'a Place>) {
    let push_operand = |op: &'a Operand, places: &mut Vec<&'a Place>| {
        if let Operand::Copy(place) | Operand::Move(place) = op {
            places.push(place);
        }
    };
    match rvalue {
        Rvalue::Use(op, _)
        | Rvalue::Repeat(op, _)
        | Rvalue::Cast(_, op, _)
        | Rvalue::UnaryOp(_, op) => push_operand(op, places),
        Rvalue::BinaryOp(_, op1, op2) | Rvalue::CheckedBinaryOp(_, op1, op2) => {
            push_operand(op1, places);
            push_operand(op2, places);
        }
        Rvalue::Ref(_, _, place)
        | Rvalue::AddressOf(_, place)
        | Rvalue::Len(place)
        | Rvalue::CopyForDeref(place)
        | Rvalue::Discriminant(place)
        | Rvalue::Reborrow(_, _, place) => places.push(place),
        Rvalue::Aggregate(_, operands) => {
            for op in operands {
                push_operand(op, places);
            }
        }
        Rvalue::ThreadLocalRef(..) => {}
    }
}
