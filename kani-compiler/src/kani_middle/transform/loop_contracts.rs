// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! This module contains code related to the MIR-to-MIR pass to enable loop contracts.
//!

use super::{TransformPass, instance_body};
use crate::kani_middle::KaniAttributes;
use crate::kani_middle::codegen_units::{CodegenUnit, Stubs};
use crate::kani_middle::kani_functions::KaniModel;
use crate::kani_middle::transform::TransformationType;
use crate::kani_middle::transform::body::{
    InsertPosition, MutMirVisitor, MutableBody, SourceInstruction, synthetic_source_info,
};
use crate::kani_middle::transform::stubs::ExternFnStubPass;
use crate::kani_queries::QueryDb;
use crate::rustc_public::CrateDef;
use itertools::Itertools;
use rustc_middle::ty::TyCtxt;
use rustc_public::mir::mono::Instance;
use rustc_public::mir::visit::{Location, PlaceContext};
use rustc_public::mir::{
    AggregateKind, BasicBlock, BasicBlockIdx, Body, BorrowKind, ConstOperand, CopyNonOverlapping,
    Local, MirVisitor, Mutability, NonDivergingIntrinsic, Operand, Place, ProjectionElem,
    RawPtrKind, Rvalue, Statement, StatementKind, SwitchTargets, Terminator, TerminatorKind,
    UnwindAction, VarDebugInfoContents, WithRetag,
};
use rustc_public::rustc_internal;
use rustc_public::ty::{
    FnDef, GenericArgKind, GenericArgs, MirConst, Region, RegionKind, RigidTy, Ty, TyKind, UintTy,
};
use rustc_span::{Symbol, sym};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt::Debug;

#[derive(Debug, Default, Clone)]
pub struct LoopContractPass {
    /// Cache KaniRunContract function used to implement contracts.
    run_contract_fn: Option<FnDef>,
    /// Cache callee loop contract evaluator functions (arity 0, 1, 2) for `kani#4893`.
    run_callee_contract_0: Option<FnDef>,
    run_callee_contract_1: Option<FnDef>,
    run_callee_contract_2: Option<FnDef>,
    /// The map from original loop head to the new loop latch.
    /// We use this map to redirect all original loop latches to a new single loop latch.
    new_loop_latches: HashMap<usize, usize>,
    /// The map from original loop head to the locals that this transformation (together with
    /// the rewrite of the loop by `#[kani::loop_invariant]`) makes live across iterations of
    /// that loop, although they are not visible to the user at the loop contract: the
    /// pattern of a `for` loop, and the variables declared in the loop body (and the
    /// temporaries) whose initialization is copied to the loop head.
    /// See [LoopContractPass::add_generated_loop_modifies].
    generated_loop_locals: HashMap<usize, HashSet<usize>>,
    /// The locals to add to the loop modifies clause of each loop of the last transformed body,
    /// by the instance of the register function that the loop latch calls. Taken by
    /// [BodyTransformation](super::BodyTransformation) after each transformation, which keys
    /// them by the instance of the body as well.
    generated_loop_modifies: Vec<(Instance, Vec<Local>)>,
    /// The `kani_loop_modifies` binding of the loop modifies clause of each loop of the last
    /// transformed body, with the instance of the register function of that loop. Taken by
    /// [BodyTransformation](super::BodyTransformation) after each transformation, which keys
    /// them by the instance of the body as well. See [LoopContractPass::find_loop_modifies_bindings].
    loop_modifies_bindings: Vec<(Local, Instance)>,
    /// Stubs active in this codegen unit, so call-site loop-contract inlining does not bypass
    /// stub replacements.
    stubs: Stubs,
}

impl TransformPass for LoopContractPass {
    /// The type of transformation that this pass implements.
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
        query_db.args().unstable_features.iter().any(|arg| arg == "loop-contracts")
    }

    /// Run a transformation pass on the whole codegen unit.
    ///
    /// This pass will perform the following operations:
    /// 1. Replace the body of `kani_register_loop_contract` by `kani::internal::run_contract_fn`
    ///    to invoke the closure.
    ///
    /// 2. Transform loops with contracts from
    ///    ```ignore
    ///    bb_idx: {
    ///         loop_head_stmts
    ///         _v = kani_register_loop_contract(move args) -> [return: terminator_target];
    ///    }
    ///
    ///    ...
    ///    loop_body_blocks
    ///    ...
    ///
    ///    loop_latch_block: {
    ///         loop_latch_stmts
    ///         goto -> bb_idx;
    ///    }
    ///    ```
    ///    to blocks
    ///    ```ignore
    ///    bb_idx: {
    ///         loop_head_stmts
    ///         _v = true
    ///         goto -> terminator_target
    ///    }
    ///
    ///    ...
    ///    loop_body_blocks
    ///    ...
    ///
    ///    loop_latch_block: {
    ///         loop_latch_stmts
    ///         goto -> bb_new_loop_latch;
    ///    }
    ///
    ///    bb_new_loop_latch: {
    ///         loop_head_body
    ///         _v = kani_register_loop_contract(move args) -> [return: terminator_target];
    ///    }
    ///    ```
    fn transform(&mut self, tcx: TyCtxt, body: Body, instance: Instance) -> (bool, Body) {
        self.new_loop_latches = HashMap::new();
        self.generated_loop_locals = HashMap::new();
        self.generated_loop_modifies = Vec::new();
        self.loop_modifies_bindings = Vec::new();
        match instance.ty().kind().rigid().unwrap() {
            RigidTy::FnDef(_func, args) => {
                if KaniAttributes::for_instance(tcx, instance).fn_marker()
                    == Some(Symbol::intern("kani_register_loop_contract"))
                {
                    // Replace the body of the register function with `run_contract_fn`'s.
                    let run = Instance::resolve(self.run_contract_fn.unwrap(), args).unwrap();
                    (true, run.body().unwrap())
                } else {
                    self.transform_body_with_loop(tcx, body)
                }
            }
            RigidTy::Closure(_, _) => self.transform_body_with_loop(tcx, body),
            _ => {
                /* static variables case */
                (false, body)
            }
        }
    }

    fn take_generated_loop_modifies(&mut self) -> Vec<(Instance, Vec<Local>)> {
        std::mem::take(&mut self.generated_loop_modifies)
    }

    fn take_loop_modifies_bindings(&mut self) -> Vec<(Local, Instance)> {
        std::mem::take(&mut self.loop_modifies_bindings)
    }
}

/// Replaces the uses of the locals of the first pattern of a `for` loop by the corresponding
/// locals of the nth pattern, see [LoopContractPass::replace_first_pat_by_nth_pat].
/// The assigned places of statements and the dropped places are not changed: renaming the drop
/// of the first pattern at the end of its scope would drop the value of the nth pattern, which
/// the loop body has already dropped.
struct FirstPatRenamer<'a> {
    firstprj_nthprj: &'a HashMap<usize, usize>,
}

impl FirstPatRenamer<'_> {
    fn rename(&self, place: &mut Place) {
        if let Some(nthlocal) = self.firstprj_nthprj.get(&place.local) {
            place.local = *nthlocal;
        }
        for elem in place.projection.iter_mut() {
            if let ProjectionElem::Index(local) = elem
                && let Some(nthlocal) = self.firstprj_nthprj.get(local)
            {
                *local = *nthlocal;
            }
        }
    }
}

impl MutMirVisitor for FirstPatRenamer<'_> {
    fn visit_operand(&mut self, operand: &mut Operand) {
        if let Operand::Copy(place) | Operand::Move(place) = operand {
            self.rename(place);
        }
    }

    fn visit_rvalue(&mut self, rvalue: &mut Rvalue) {
        match rvalue {
            Rvalue::Ref(_, _, place)
            | Rvalue::AddressOf(_, place)
            | Rvalue::CopyForDeref(place)
            | Rvalue::Discriminant(place)
            | Rvalue::Len(place) => self.rename(place),
            _ => {}
        }
        self.super_rvalue(rvalue)
    }
}

impl LoopContractPass {
    pub fn new(_tcx: TyCtxt, queries: &QueryDb, unit: &CodegenUnit) -> LoopContractPass {
        if !unit.harnesses.is_empty() {
            let run_contract_fn =
                queries.kani_functions().get(&KaniModel::RunLoopContract.into()).copied();
            assert!(run_contract_fn.is_some(), "Failed to find Kani run contract function");
            let run_callee_contract_0 =
                queries.kani_functions().get(&KaniModel::RunCalleeLoopContract0.into()).copied();
            let run_callee_contract_1 =
                queries.kani_functions().get(&KaniModel::RunCalleeLoopContract1.into()).copied();
            let run_callee_contract_2 =
                queries.kani_functions().get(&KaniModel::RunCalleeLoopContract2.into()).copied();
            LoopContractPass {
                run_contract_fn,
                run_callee_contract_0,
                run_callee_contract_1,
                run_callee_contract_2,
                new_loop_latches: HashMap::new(),
                generated_loop_locals: HashMap::new(),
                generated_loop_modifies: Vec::new(),
                loop_modifies_bindings: Vec::new(),
                stubs: unit.stubs.clone(),
            }
        } else {
            // If reachability mode is PubFns or Tests, we just remove any contract logic.
            // Note that in this path there is no proof harness.
            LoopContractPass::default()
        }
    }

    /// Generate the body of loop head block by dropping all statements
    /// except for `StorageLive` and `StorageDead`.
    fn get_loop_head_block(&self, block: &BasicBlock) -> BasicBlock {
        let new_stmts: Vec<Statement> = block
            .statements
            .iter()
            .filter(|stmt| {
                matches!(stmt.kind, StatementKind::StorageLive(_) | StatementKind::StorageDead(_))
            })
            .cloned()
            .collect();
        BasicBlock { statements: new_stmts, terminator: block.terminator.clone() }
    }

    /// Remove `StorageDead closure_var` to avoid invariant closure becoming dead.
    fn make_invariant_closure_alive(&self, body: &mut MutableBody, bb_idx: usize) {
        let mut stmts = body.blocks()[bb_idx].statements.clone();
        if stmts.is_empty() || !matches!(stmts[0].kind, StatementKind::StorageDead(_)) {
            unreachable!(
                "The assumptions for loop-contracts transformation are violated by some other transformation. \
            Please report github.com/model-checking/kani/issues/new?template=bug_report.md"
            );
        }
        stmts.remove(0);
        body.replace_statements(&SourceInstruction::Terminator { bb: bb_idx }, stmts);
    }

    //Get all user defined variables in the function (not the compiler-generated ones)
    //Note that there might be user defined variables with the same user defined names,
    //but they are all have different MIR-generated names.
    fn get_user_defined_variables(&self, body: &MutableBody) -> Vec<usize> {
        let mut user_vars = Vec::new();

        // Iterate through all locals
        for (idx, _) in body.locals().iter().enumerate() {
            // Skip the return place (local 0)
            if idx == 0 {
                continue;
            }

            // Check if this is a user-defined variable (not a compiler temp)
            let is_user_defined = body.var_debug_info().iter().any(|info| {
            matches!(&info.value, VarDebugInfoContents::Place(place) if place.local == idx)
        });

            if is_user_defined {
                user_vars.push(idx);
            }
        }

        user_vars
    }

    // Get the list of tuples:
    // (firstpat, the block_id where firstpat get assigned, the corresponding nthpat, the block_id where nthpat get assigned)
    fn get_first_pats_and_nth_pats(&self, body: &MutableBody) -> Vec<(usize, usize, usize, usize)> {
        let mut first_pats_and_nth_pats: Vec<(usize, usize, usize, usize)> = Vec::new();
        let mut current_firstpat = 0;
        let mut current_firstpat_pos = 0;
        for (blockid, block) in body.blocks().iter().enumerate() {
            if let TerminatorKind::Call {
                func: terminator_func,
                args: _,
                destination: dest,
                target: _,
                unwind: _,
            } = &block.terminator.kind
            {
                // Get the function signature of the terminator call.
                let Some(RigidTy::FnDef(fn_def, _)) = terminator_func
                    .ty(body.locals())
                    .ok()
                    .map(|fn_ty| fn_ty.kind().rigid().unwrap().clone())
                else {
                    continue;
                };
                if fn_def.name() == "kani::KaniIter::first" {
                    current_firstpat = dest.local;
                    current_firstpat_pos = blockid;
                }
                if fn_def.name() == "kani::KaniIter::nth" && current_firstpat != 0 {
                    first_pats_and_nth_pats.push((
                        current_firstpat,
                        dest.local,
                        current_firstpat_pos,
                        blockid,
                    ));
                    current_firstpat = 0
                }
            }
        }
        first_pats_and_nth_pats
    }

    /// Get the locals of the bindings of `#[kani::loop_modifies]` clauses (see
    /// `loop_modifies_binding` in `kani_macros`). Codegen does not generate the assignment of a
    /// binding that is attached to a loop, so they must not be copied to the head of an
    /// enclosing loop, which would add them to the write set of that loop (see
    /// [LoopContractPass::add_generated_loop_modifies]) and fail the check that this write set is
    /// included in the write set of a loop around it.
    fn get_loop_modifies_bindings(&self, body: &MutableBody) -> Vec<usize> {
        body.var_debug_info()
            .iter()
            .filter(|info| {
                info.name == "kani_loop_modifies"
                    || info.name == "kani_callee_loop_modifies"
                    || info.name == "__kani_empty_loop_clause"
            })
            .filter_map(|info| info.local())
            .collect()
    }

    /// Get the locals of the bindings of `#[kani::loop_decreases]` clauses (see `loop_decreases`
    /// in `kani_macros`). They must not be copied to the head of an enclosing loop, since codegen
    /// attaches a clause to the first loop head after the assignment of its binding.
    fn get_loop_decreases_bindings(&self, body: &MutableBody) -> Vec<usize> {
        body.var_debug_info()
            .iter()
            .filter(|info| info.name == "kani_loop_decreases")
            .filter_map(|info| info.local())
            .collect()
    }

    // This Vec includes the user defined variables together with the tuple-typed variable
    // thst store the return of "kani::KaniIter::first" function
    fn get_storage_moving_variables(&self, body: &MutableBody) -> Vec<usize> {
        let first_nth_list = self.get_first_pats_and_nth_pats(body);
        let modifies_bindings = self.get_loop_modifies_bindings(body);
        let decreases_bindings = self.get_loop_decreases_bindings(body);
        let clause_locals = Self::get_clause_bracket_locals(body);
        let mut moving_vars = self.get_user_defined_variables(body);
        moving_vars.retain(|local| {
            !modifies_bindings.contains(local)
                && !decreases_bindings.contains(local)
                && !clause_locals.contains(local)
        });
        for (firstvar, _, _, _) in first_nth_list {
            if !moving_vars.contains(&firstvar) {
                moving_vars.push(firstvar);
            }
        }
        moving_vars
    }

    /// The locals of the code that evaluates a loop contract expression as a clause (see
    /// `bracket_clause` in `kani_macros`). Their initialization must not be moved to the loop
    /// head: it is computed in the clause evaluation.
    fn get_clause_bracket_locals(body: &MutableBody) -> HashSet<usize> {
        body.var_debug_info()
            .iter()
            .filter(|info| info.name.starts_with("__kani_clause_"))
            .filter_map(|info| info.local())
            .collect()
    }

    // Return the same Terminator with new destination
    fn terminator_of_new_destination(old: Terminator, new_destination_local: usize) -> Terminator {
        let mut terminator = old.clone();
        if let TerminatorKind::Call {
            func: terminator_func,
            args: terminator_args,
            destination: old_destination,
            target: terminator_target,
            unwind: terminator_unwind,
        } = &terminator.kind
        {
            let mut new_destination = old_destination.clone();
            new_destination.local = new_destination_local;
            terminator.kind = TerminatorKind::Call {
                func: terminator_func.clone(),
                args: terminator_args.clone(),
                destination: new_destination,
                target: *terminator_target,
                unwind: *terminator_unwind,
            };
        }
        terminator
    }

    // Replace the "firstpat" vars with its corresponding "nthpat" vars
    // See the comments in kani/library/kani_macros/src/sysroot/loop_contracts/mod.rs
    // Return `false` if the loop head of one of these `for` loops could not be found. An error
    // has been emitted in that case, and the body must not be transformed further.
    fn replace_first_pat_by_nth_pat(&mut self, tcx: TyCtxt, body: &mut MutableBody) -> bool {
        let first_nth_list = self.get_first_pats_and_nth_pats(body);
        for (firstvar, nthvar, first_blockid, nth_blockid) in first_nth_list {
            let span = body.blocks()[first_blockid].terminator.source_info.span;
            // The blocks that the calls to "kani::KaniIter::first" and "kani::KaniIter::nth" return
            // to, which destructure the pattern.
            let (Some(first_target), Some(nth_target)) =
                (Self::call_target(body, first_blockid), Self::call_target(body, nth_blockid))
            else {
                Self::emit_for_loop_head_error(tcx, span);
                return false;
            };
            // Find the loop head and the blocks between the "kani::KaniIter::first" call and the
            // loop head, before changing the body.
            let Some((loop_head, blocks_before_head)) =
                self.find_for_loop_head(body, tcx, first_target, nth_blockid)
            else {
                Self::emit_for_loop_head_error(tcx, span);
                return false;
            };
            // The loop head ends with a borrow of the loop invariant closure.
            if !matches!(
                body.blocks()[loop_head].statements.last().map(|s| &s.kind),
                Some(StatementKind::Assign(_, Rvalue::Ref(..)))
            ) {
                Self::emit_for_loop_head_error(tcx, span);
                return false;
            }

            // Replace firstpat by nthpat in the destination of "kani::KaniIter::first" function call
            let old_terminator = body.blocks()[first_blockid].terminator.clone();
            let new_terminator = Self::terminator_of_new_destination(old_terminator, nthvar);
            body.replace_terminator(
                &SourceInstruction::Terminator { bb: first_blockid },
                new_terminator,
            );
            // Add the StorageLive(nthpat) statement at the begining of the same block
            let storagelive_stmt = Statement {
                kind: StatementKind::StorageLive(nthvar),
                source_info: synthetic_source_info(span),
            };
            body.insert_stmt(
                storagelive_stmt,
                &mut SourceInstruction::Statement { idx: 0, bb: first_blockid },
                InsertPosition::Before,
            );

            // Remove the StorageLive(firstpat) statement in the same block if any
            let mut storageliveid = None;
            for (id, stmt) in body.blocks()[first_blockid].statements.iter().enumerate() {
                if let StatementKind::StorageLive(local) = &stmt.kind
                    && *local == firstvar
                {
                    storageliveid = Some(id)
                }
            }
            if let Some(id) = storageliveid {
                body.remove_stmt(first_blockid, id);
            }

            // Construct the HashMap of the firstpat projections with  nthpat projections
            let firstprj_stmts_copy = body.blocks()[first_target].statements.clone();
            let nthprj_stmts_copy = body.blocks()[nth_target].statements.clone();
            let mut firstprj_nthprj: HashMap<usize, usize> = HashMap::new();
            firstprj_nthprj.insert(firstvar, nthvar);

            // Only user variables (pattern bindings) are paired up with their nthpat
            // counterparts. Compiler-generated temporaries (e.g. the deref temporaries
            // that destructuring patterns like `&x` introduce) must not be paired:
            // their assignments are kept in place (with the rvalue redirected to
            // nthvar) so that later statements reading them remain well-defined.
            // Note: before rust-lang/rust#145513 such temporaries were assigned via
            // `Rvalue::CopyForDeref` and thus never matched the `Rvalue::Use` pattern
            // below; nowadays they are plain `Rvalue::Use(Operand::Copy)` assignments.
            let user_vars = self.get_user_defined_variables(body);
            for fstmt in firstprj_stmts_copy.iter() {
                if let StatementKind::Assign(fprjplace, frval) = &fstmt.kind
                    && let Rvalue::Use(Operand::Copy(firstpatplace), _) = frval
                    && firstpatplace.local == firstvar
                    && user_vars.contains(&fprjplace.local)
                {
                    let firstprj = fprjplace.local;
                    for istmt in nthprj_stmts_copy.iter() {
                        if let StatementKind::Assign(iprjplace, irval) = &istmt.kind
                            && let Rvalue::Use(Operand::Copy(nthpatplace), _) = irval
                            && nthpatplace.local == nthvar
                            && nthpatplace.projection == firstpatplace.projection
                        {
                            let nthprj = iprjplace.local;
                            firstprj_nthprj.insert(firstprj, nthprj);
                            break;
                        }
                    }
                }
            }

            // Replace the firstpat (and its projections) with nthpat (and its projections)
            // in the places where they may get involved, which includes, the comments in code.
            // First, in the block that  "kani::KaniIter::first" is called
            let mut new_stmts: Vec<Statement> = Vec::new();
            for stmt in firstprj_stmts_copy.iter() {
                let mut new_stmt = stmt.clone();

                match &stmt.kind {
                    // The StorageLive statements of the projections
                    // There might be some without StorageLive statements
                    // So we just remove them and add a new one for each nthpat projection later
                    StatementKind::StorageLive(local) => {
                        if !firstprj_nthprj.contains_key(local) {
                            new_stmts.push(new_stmt);
                        }
                    }
                    // The assign statements of the projections
                    StatementKind::Assign(fprjplace, frval) => {
                        match frval {
                            Rvalue::Use(Operand::Copy(firstpatplace), _) => {
                                if firstpatplace.local == firstvar {
                                    let mut nthpatplace = firstpatplace.clone();
                                    nthpatplace.local = nthvar;
                                    let newrval =
                                        Rvalue::Use(Operand::Copy(nthpatplace), WithRetag::No);
                                    if let Some(nthprj) = firstprj_nthprj.get(&fprjplace.local) {
                                        // A user pattern binding: redirect the assignment to
                                        // the corresponding nthpat projection variable.
                                        new_stmt.kind = StatementKind::Assign(
                                            Place {
                                                local: *nthprj,
                                                projection: fprjplace.projection.clone(),
                                            },
                                            newrval,
                                        );
                                    } else {
                                        // A compiler-generated temporary (e.g. a deref
                                        // temporary, `Rvalue::CopyForDeref` before
                                        // rust-lang/rust#145513): keep the assigned place and
                                        // only redirect the rvalue to read from nthvar, so
                                        // that following statements dereferencing the
                                        // temporary keep working.
                                        new_stmt.kind =
                                            StatementKind::Assign(fprjplace.clone(), newrval);
                                    }
                                }
                            }
                            Rvalue::CopyForDeref(firstpatplace) => {
                                if firstpatplace.local == firstvar {
                                    let mut nthpatplace = firstpatplace.clone();
                                    nthpatplace.local = nthvar;
                                    let newrval = Rvalue::CopyForDeref(nthpatplace);
                                    new_stmt.kind =
                                        StatementKind::Assign(fprjplace.clone(), newrval);
                                }
                            }
                            _ => {
                                if let Some(nthprj) = firstprj_nthprj.get(&fprjplace.local) {
                                    new_stmt.kind = StatementKind::Assign(
                                        Place {
                                            local: *nthprj,
                                            projection: fprjplace.projection.clone(),
                                        },
                                        frval.clone(),
                                    )
                                }
                            }
                        }
                        new_stmts.push(new_stmt);
                    }
                    _ => new_stmts.push(new_stmt),
                }
            }

            body.replace_statements(
                &SourceInstruction::Statement { idx: 0, bb: first_target },
                new_stmts,
            );

            // Second, in the blocks between that block and the loop head (e.g., the `on_entry`
            // variables, or the clauses of a `#[kani::loop_modifies]` or `#[kani::loop_decreases]`
            // written after `#[kani::loop_invariant]`), and in the loop head itself, which
            // creates the loop invariant closure.
            for block in blocks_before_head.into_iter().chain(std::iter::once(loop_head)) {
                Self::redirect_first_pat_uses(body, block, &firstprj_nthprj);
            }

            // Remove the StorageDead statements of nthpat and its projections
            let mut new_blocks = Vec::new();
            for (block_id, block) in body.blocks().iter().enumerate() {
                let mut new_stmts = Vec::new();
                for stmt in block.statements.iter() {
                    match &stmt.kind {
                        StatementKind::StorageDead(local) => {
                            if !firstprj_nthprj.values().contains(local) {
                                new_stmts.push(stmt.clone())
                            }
                        }
                        StatementKind::StorageLive(local) => {
                            if !(firstprj_nthprj.values().contains(local) && block_id == nth_target)
                            {
                                new_stmts.push(stmt.clone())
                            }
                        }
                        _ => new_stmts.push(stmt.clone()),
                    }
                }
                new_blocks.push((block_id, new_stmts));
            }

            for (block_id, stmts) in new_blocks {
                body.replace_statements(
                    &SourceInstruction::Statement { idx: 0, bb: block_id },
                    stmts,
                );
            }

            // The nthpat and its projections are assigned both before the loop and in each
            // iteration.
            self.generated_loop_locals
                .entry(loop_head)
                .or_default()
                .extend(firstprj_nthprj.values().copied());
        }
        true
    }

    /// The block that the call terminating `block` returns to, if `block` ends with a call.
    fn call_target(body: &MutableBody, block: usize) -> Option<usize> {
        match &body.blocks()[block].terminator.kind {
            TerminatorKind::Call { target, .. } => *target,
            _ => None,
        }
    }

    fn emit_for_loop_head_error(tcx: TyCtxt, span: rustc_public::ty::Span) {
        tcx.dcx()
            .struct_span_err(
                rustc_internal::internal(tcx, span),
                "Kani could not find the loop head of this `for` loop with a loop contract",
            )
            .with_note(
                "this can happen when an expression of the loop contract, \
                 e.g. in `#[kani::loop_modifies]`, diverges",
            )
            .emit();
    }

    /// Collect the blocks reachable from `starts` without going through a loop head (a block
    /// that ends with a call to the register function of a loop contract).
    /// Return the visited blocks that are not loop heads, and the loop heads that were reached,
    /// both in breadth-first order.
    fn reachable_before_loop_heads(
        &self,
        body: &MutableBody,
        tcx: TyCtxt,
        starts: Vec<usize>,
    ) -> (Vec<usize>, Vec<usize>) {
        let mut visited: HashSet<usize> = starts.iter().copied().collect();
        let mut queue: VecDeque<usize> = starts.into_iter().collect();
        let mut blocks = Vec::new();
        let mut loop_heads = Vec::new();
        while let Some(block) = queue.pop_front() {
            if self.is_loop_head(body, tcx, block) {
                loop_heads.push(block);
                continue;
            }
            blocks.push(block);
            for succ in body.blocks()[block].terminator.successors() {
                if visited.insert(succ) {
                    queue.push_back(succ);
                }
            }
        }
        (blocks, loop_heads)
    }

    /// Find the loop head of the `for` loop whose pattern is first assigned by the call to
    /// "kani::KaniIter::first" that returns to `first_target`, and whose body calls
    /// "kani::KaniIter::nth" in `nth_blockid`.
    ///
    /// The loop head is not necessarily right after `first_target`: the `for` loop rewrite (see
    /// library/kani_macros/src/sysroot/loop_contracts/mod.rs) evaluates the `on_entry` variables,
    /// the `prev` variables and the first iteration, and the clauses of the attributes that
    /// follow `#[kani::loop_invariant]` (e.g., `#[kani::loop_modifies(&a[i])]`, whose bounds
    /// check needs a block of its own) between the two.
    /// Return the loop head and the blocks visited before reaching it, or `None` if no loop head
    /// can be reached from `first_target`.
    fn find_for_loop_head(
        &self,
        body: &MutableBody,
        tcx: TyCtxt,
        first_target: usize,
        nth_blockid: usize,
    ) -> Option<(usize, Vec<usize>)> {
        let (blocks_before_head, loop_heads) =
            self.reachable_before_loop_heads(body, tcx, vec![first_target]);
        // With `prev`, other loops may be reachable as well (after the loop, through the branch
        // that does not enter the loop). The loop head of this `for` loop is the one whose body
        // calls "kani::KaniIter::nth".
        let loop_head = loop_heads.into_iter().find(|loop_head| {
            let successors = body.blocks()[*loop_head].terminator.successors();
            self.reachable_before_loop_heads(body, tcx, successors).0.contains(&nth_blockid)
        })?;
        Some((loop_head, blocks_before_head))
    }

    /// Replace the first pattern (and its projections) by the nth pattern (and its projections)
    /// in the operands, borrows and index projections of `block`.
    fn redirect_first_pat_uses(
        body: &mut MutableBody,
        block: usize,
        firstprj_nthprj: &HashMap<usize, usize>,
    ) {
        let mut new_block = body.blocks()[block].clone();
        FirstPatRenamer { firstprj_nthprj }.visit_basic_block(&mut new_block);
        body.replace_statements(
            &SourceInstruction::Statement { idx: 0, bb: block },
            new_block.statements,
        );
        body.replace_terminator(&SourceInstruction::Terminator { bb: block }, new_block.terminator);
    }

    // Get all the kaniiter variables of for loops
    fn get_kaniiter_variables(&self, body: &MutableBody) -> Vec<usize> {
        let mut user_vars = Vec::new();

        // Iterate through all locals
        for (idx, _) in body.locals().iter().enumerate() {
            // Skip the return place (local 0)
            if idx == 0 {
                continue;
            }
            let is_user_defined = body.var_debug_info().iter().any(|info| {
                matches!(&info.value, VarDebugInfoContents::Place(place) if place.local == idx)
                    && info.name.contains("kaniiter")
                    && !info.name.contains("kani_iter_len")
            });
            if is_user_defined {
                user_vars.push(idx);
            }
        }

        user_vars
    }

    fn is_loop_head(&self, body: &MutableBody, tcx: TyCtxt, block_idx: usize) -> bool {
        let terminator = body.blocks()[block_idx].terminator.clone();
        if let TerminatorKind::Call {
            func: terminator_func,
            args: terminator_args,
            destination: _,
            target: _,
            unwind: _,
        } = &terminator.kind
        {
            // Get the function signature of the terminator call.
            let Some(RigidTy::FnDef(fn_def, _)) = terminator_func
                .ty(body.locals())
                .ok()
                .map(|fn_ty| fn_ty.kind().rigid().unwrap().clone())
            else {
                return false;
            };
            // The basic blocks end with register functions are loop head blocks.
            KaniAttributes::for_def_id(tcx, fn_def.def_id()).fn_marker()
                == Some(Symbol::intern("kani_register_loop_contract"))
                && matches!(&terminator_args[1], Operand::Constant(op) if op.const_.eval_target_usize().unwrap() == 0)
        } else {
            false
        }
    }

    //Get all loop-positions: (loop_head_id, loop_latch_id) in the body
    fn get_loop_positions(&self, body: &MutableBody, tcx: TyCtxt) -> Vec<(usize, usize)> {
        let mut loop_pos: Vec<(usize, usize)> = Vec::new();
        for (block_idx, _) in body.blocks().iter().enumerate() {
            if self.is_loop_head(body, tcx, block_idx) {
                let loop_latch_id = self.get_last_loop_latch_id(body, block_idx);
                loop_pos.push((block_idx, loop_latch_id));
            }
        }
        loop_pos
    }

    //Get the associated loop-head of a block_id
    fn get_associated_loop_head(
        &self,
        block_idx: usize,
        loop_positions: &Vec<(usize, usize)>,
    ) -> Option<usize> {
        let mut current_loop_head: Option<usize> = None;
        for (loop_head_idx, loop_latch_idx) in loop_positions {
            if block_idx > *loop_head_idx && block_idx <= *loop_latch_idx {
                current_loop_head = Some(*loop_head_idx);
            }
        }
        current_loop_head
    }

    //Create a Hashmap for a block_id and its associated loop-head
    fn get_associated_loop_head_hashmap(
        &self,
        body: &MutableBody,
        tcx: TyCtxt,
    ) -> HashMap<usize, usize> {
        let loop_positions = self.get_loop_positions(body, tcx);
        let mut loop_head_map: HashMap<usize, usize> = HashMap::new();
        for (block_idx, _) in body.blocks().iter().enumerate() {
            let loop_head = self.get_associated_loop_head(block_idx, &loop_positions);
            if let Some(loop_head) = loop_head {
                loop_head_map.insert(block_idx, loop_head);
            }
        }
        loop_head_map
    }

    ///In case of nested loop, if a variable is declared and initiated inside a loop body, and assigned inside an inner-loop,
    ///then CBMC cannot infer the assign clause for the inner-loop after the loop-contract transformation.
    //Move all variables initiation using assign inside the loop body to the loop-head
    fn move_storagelive_assign_to_loophead(
        &mut self,
        body: &mut MutableBody,
        loop_head_map: &HashMap<usize, usize>,
    ) -> Vec<usize> {
        let mut add_assign_list: Vec<(usize, Statement)> = Vec::new();
        let mut found_local_list: Vec<usize> = Vec::new();
        let modifies_bindings = self.get_loop_modifies_bindings(body);
        let decreases_bindings = self.get_loop_decreases_bindings(body);
        let clause_locals = Self::get_clause_bracket_locals(body);
        let mut localvars = self.get_user_defined_variables(body);
        localvars.retain(|local| {
            !modifies_bindings.contains(local)
                && !decreases_bindings.contains(local)
                && !clause_locals.contains(local)
        });
        let mut blocks_stmts: Vec<(usize, Vec<Statement>)> = Vec::new();
        for (block_idx, block) in body.blocks().iter().enumerate() {
            if loop_head_map.get(&block_idx).is_none() {
                blocks_stmts.push((block_idx, block.statements.clone()));
                continue;
            }
            let closest_loop_head = *loop_head_map.get(&block_idx).unwrap();
            let stmts_len = block.statements.len();
            let mut new_stmts: Vec<Statement> = Vec::new();
            let mut stmt_idx = 0;
            while stmt_idx < stmts_len {
                let stmt = block.statements[stmt_idx].clone();
                if stmt_idx + 1 >= stmts_len {
                    new_stmts.push(stmt.clone());
                    break;
                }
                match stmt.kind {
                    StatementKind::StorageLive(local)
                        if (localvars.contains(&local) && !found_local_list.contains(&local)) =>
                    {
                        let next_stmt = block.statements[stmt_idx + 1].clone();
                        //Case 1: StorageLive followed by an assign
                        if matches!(next_stmt.kind.clone(), StatementKind::Assign(lhs,_) if lhs.local == local)
                        {
                            found_local_list.push(local);
                            self.record_generated_loop_local(closest_loop_head, local);
                            add_assign_list.push((closest_loop_head, stmt.clone()));
                            add_assign_list.push((closest_loop_head, next_stmt.clone()));
                            new_stmts.push(next_stmt.clone());
                            stmt_idx += 2;
                            continue;
                        }
                        //Case 2: for Clone(): StorageLive followed by an StorageLive of a temp var, an assign ref of the temp var,
                        //Then an assign of the current local, then a StorageDead of the temp var
                        if let StatementKind::StorageLive(temp_local) = next_stmt.kind.clone()
                            && let Some(third_stmt) = block.statements.get(stmt_idx + 2)
                            && let Some(fourth_stmt) = block.statements.get(stmt_idx + 3)
                            && let Some(fifth_stmt) = block.statements.get(stmt_idx + 4)
                            && matches!(third_stmt.kind.clone(), StatementKind::Assign(lhs, _) if lhs.local == temp_local)
                            && matches!(fourth_stmt.kind.clone(), StatementKind::Assign(lhs, _) if lhs.local == local)
                            && matches!(fifth_stmt.kind.clone(), StatementKind::StorageDead(dead_local) if dead_local == temp_local)
                        {
                            found_local_list.push(local);
                            self.record_generated_loop_local(closest_loop_head, local);
                            if temp_local > body.arg_count() && !localvars.contains(&temp_local) {
                                self.record_generated_loop_local(closest_loop_head, temp_local);
                            }
                            add_assign_list.push((closest_loop_head, stmt.clone()));
                            add_assign_list.push((closest_loop_head, next_stmt.clone()));
                            add_assign_list.push((closest_loop_head, third_stmt.clone()));
                            add_assign_list.push((closest_loop_head, fourth_stmt.clone()));
                            add_assign_list.push((closest_loop_head, fifth_stmt.clone()));
                            new_stmts.push(next_stmt.clone());
                            new_stmts.push(third_stmt.clone());
                            new_stmts.push(fourth_stmt.clone());
                            new_stmts.push(fifth_stmt.clone());
                            stmt_idx += 5;
                            continue;
                        }
                    }
                    _ => (),
                }
                new_stmts.push(stmt.clone());
                stmt_idx += 1;
            }
            blocks_stmts.push((block_idx, new_stmts));
        }

        for (block_idx, new_stmts) in blocks_stmts {
            body.replace_statements(&SourceInstruction::Terminator { bb: block_idx }, new_stmts);
        }

        for (block_idx, stmt) in add_assign_list {
            body.insert_stmt(
                stmt,
                &mut SourceInstruction::Terminator { bb: block_idx },
                InsertPosition::Before,
            );
        }
        found_local_list
    }

    /// Record that `local` is made live across the iterations of the loop with head `loop_head`
    /// by this transformation, see [LoopContractPass::generated_loop_locals].
    fn record_generated_loop_local(&mut self, loop_head: usize, local: usize) {
        self.generated_loop_locals.entry(loop_head).or_default().insert(local);
    }

    fn terminator_of_new_target(old: Terminator, new_target: usize) -> Terminator {
        let mut terminator = old.clone();
        if let TerminatorKind::Call {
            func: terminator_func,
            args: terminator_args,
            destination: terminator_destination,
            target: _,
            unwind: terminator_unwind,
        } = &terminator.kind
        {
            terminator.kind = TerminatorKind::Call {
                func: terminator_func.clone(),
                args: terminator_args.clone(),
                destination: terminator_destination.clone(),
                target: Some(new_target),
                unwind: *terminator_unwind,
            };
        }
        terminator
    }

    fn block_of_new_target(old: &BasicBlock, new_target: usize) -> BasicBlock {
        let mut new_block = old.clone();
        new_block.terminator = Self::terminator_of_new_target(old.terminator.clone(), new_target);
        new_block
    }

    // Insert a list of blocks consecutively between the loop head and its next block
    fn insert_blocks_from_loophead(body: &mut MutableBody, blocks: &[BasicBlock], loophead: usize) {
        for (i, block) in blocks.iter().enumerate() {
            if i == 0 {
                let modified_block = Self::block_of_new_target(block, loophead);
                body.insert_bb(
                    modified_block,
                    &mut SourceInstruction::Terminator { bb: loophead },
                    InsertPosition::Before,
                )
            } else {
                let modified_block = if i == blocks.len() - 1 {
                    Self::block_of_new_target(block, loophead)
                } else {
                    Self::block_of_new_target(block, body.blocks().len() + 1)
                };
                body.insert_bb(
                    modified_block,
                    &mut SourceInstruction::Terminator { bb: body.blocks().len() - 1 },
                    InsertPosition::After,
                );
            }
        }
    }

    // Insert a list of blocks consecutively at the end of the body then let the final one connect to the loop-head
    fn insert_blocks_from_at_bottom_connect_to_loophead(
        body: &mut MutableBody,
        blocks: &[BasicBlock],
        loophead: usize,
    ) {
        for (i, block) in blocks.iter().enumerate() {
            let modified_block = if i == blocks.len() - 1 {
                Self::block_of_new_target(block, loophead)
            } else {
                Self::block_of_new_target(block, body.blocks().len() + 1)
            };
            body.insert_bb(
                modified_block,
                &mut SourceInstruction::Terminator { bb: body.blocks().len() - 1 },
                InsertPosition::After,
            );
        }
    }

    //Move all variables initiation using function-call inside the loop body to the loop-head
    fn move_storagelive_call_to_loophead(
        &mut self,
        body: &mut MutableBody,
        loop_head_map: &HashMap<usize, usize>,
        found_local_list: Vec<usize>,
    ) {
        let mut found_local_list = found_local_list;
        let localvars = self.get_storage_moving_variables(body);
        let forloopvars = self.get_kaniiter_variables(body);
        let mut current_user_local = 0;
        // The loop head of the block that declares `current_user_local`.
        let mut current_user_local_loop_head = 0;
        let mut current_local_decl_blocks: Vec<BasicBlock> = Vec::new();
        let mut move_call_list: Vec<(usize, Vec<BasicBlock>)> = Vec::new();
        let mut moved_locals: Vec<(usize, usize, Vec<BasicBlock>)> = Vec::new();
        let mut kaniiter_blocks: Vec<usize> = Vec::new();
        for (block_idx, block) in body.blocks().iter().enumerate() {
            let mut decl_current_user_local = false;
            let mut storage_live_block_stmt: Vec<Statement> = Vec::new();
            if loop_head_map.get(&block_idx).is_none() {
                continue;
            }
            let closest_loop_head = *loop_head_map.get(&block_idx).unwrap();
            let terminator = block.terminator.clone();
            let terminatorkind = block.terminator.kind.clone();
            for stmt in block.statements.clone() {
                if let StatementKind::StorageLive(local) = stmt.kind
                    && (localvars.contains(&local) && !found_local_list.contains(&local))
                    && current_user_local == 0
                {
                    current_user_local = local;
                    current_user_local_loop_head = closest_loop_head;
                    found_local_list.push(local);
                    decl_current_user_local = true;
                }
                if decl_current_user_local {
                    storage_live_block_stmt.push(stmt.clone());
                }
            }

            if decl_current_user_local {
                let first_block = BasicBlock {
                    statements: storage_live_block_stmt.clone(),
                    terminator: terminator.clone(),
                };
                current_local_decl_blocks.push(first_block)
            } else if current_user_local != 0 {
                current_local_decl_blocks.push(block.clone());
            }

            if let TerminatorKind::Call { destination: dest, .. } = terminatorkind.clone()
                && dest.local == current_user_local
                && current_user_local != 0
            {
                // Only a local that is declared in the body of this loop only exists for the
                // loop (a local declared in an outer loop, e.g. `let x;`, can be named in the
                // clause of this loop).
                if current_user_local_loop_head == closest_loop_head {
                    moved_locals.push((
                        closest_loop_head,
                        current_user_local,
                        current_local_decl_blocks.clone(),
                    ));
                }
                move_call_list.push((closest_loop_head, current_local_decl_blocks.clone()));
                current_local_decl_blocks.clear();
                current_user_local = 0;
            }

            if let TerminatorKind::Call { destination: dest, .. } = terminatorkind
                && forloopvars.contains(&dest.local)
            {
                kaniiter_blocks.push(block_idx);
            }
        }

        // The moved user variables, and the temporaries assigned by the moved blocks, are now
        // assigned at the loop head as well as in the loop body.
        let user_vars = self.get_user_defined_variables(body);
        for (loophead, user_local, blocks) in moved_locals {
            self.record_generated_loop_local(loophead, user_local);
            for block in &blocks {
                let assigned = block
                    .statements
                    .iter()
                    .filter_map(|stmt| match &stmt.kind {
                        StatementKind::Assign(place, _) => Some(place.local),
                        _ => None,
                    })
                    .chain(match &block.terminator.kind {
                        TerminatorKind::Call { destination, .. } => Some(destination.local),
                        _ => None,
                    });
                for local in assigned {
                    // Temporaries only, not the return place or the arguments.
                    if local > body.arg_count() && !user_vars.contains(&local) {
                        self.record_generated_loop_local(loophead, local);
                    }
                }
            }
        }

        let mut current_loop_head = 0;
        move_call_list.sort_by_key(|(closest_loop_head, _)| *closest_loop_head);
        for (loophead, blocks) in move_call_list.iter() {
            if current_loop_head != *loophead {
                Self::insert_blocks_from_loophead(body, blocks, *loophead);
                current_loop_head = *loophead;
            } else {
                Self::insert_blocks_from_at_bottom_connect_to_loophead(body, blocks, *loophead);
            }
        }

        // For the performance benefits remove the re-assign statements of kaniiter variables
        // after adding the same one at loop head
        for block_idx in kaniiter_blocks {
            let span = body.blocks()[block_idx].terminator.source_info.span;
            body.replace_terminator(
                &SourceInstruction::Terminator { bb: block_idx },
                Terminator {
                    kind: TerminatorKind::Goto { target: block_idx + 1 },
                    source_info: synthetic_source_info(span),
                },
            );
        }
    }

    //Move all storagedead inside the loop body to the loop termination block
    fn move_storagedead(&self, body: &mut MutableBody, src_block_idx: usize, dst_block_idx: usize) {
        let localvars = self.get_user_defined_variables(body);
        let storagedead_stmts: Vec<_> = body.blocks()[src_block_idx]
            .clone()
            .statements
            .iter()
            .filter(
                |stmt| matches!(stmt.kind, StatementKind::StorageDead(x) if localvars.contains(&x)),
            )
            .cloned()
            .collect();
        let other_stmts: Vec<_> = body.blocks()[src_block_idx]
            .clone()
            .statements
            .iter()
            .filter(|stmt| !matches!(stmt.kind, StatementKind::StorageDead(x) if localvars.contains(&x)))
            .cloned()
            .collect();
        body.replace_statements(&SourceInstruction::Terminator { bb: src_block_idx }, other_stmts);
        let mut new_stmts = body.blocks()[dst_block_idx].statements.clone();
        let dst_block_stmt_kind: Vec<_> = new_stmts.iter().map(|st| st.kind.clone()).collect();
        for stmt in storagedead_stmts.iter() {
            if !dst_block_stmt_kind.contains(&stmt.kind) {
                new_stmts.push(stmt.clone())
            }
        }
        body.replace_statements(&SourceInstruction::Terminator { bb: dst_block_idx }, new_stmts);
    }

    //Get the associated final loop-latch-id of a loop-head-id
    fn get_last_loop_latch_id(&self, body: &MutableBody, loop_head_id: usize) -> usize {
        let mut loop_latch_id = loop_head_id;
        for (bb_idx, block) in body.blocks().iter().enumerate() {
            match block.terminator.kind {
                TerminatorKind::Goto { target }
                    if (target == loop_head_id && bb_idx > loop_head_id) =>
                {
                    loop_latch_id = bb_idx;
                }
                _ => (),
            }
        }
        loop_latch_id
    }

    //Get the all associated loop-latch-ids of a loop-head-id
    fn get_all_loop_latch_ids(&self, body: &MutableBody, loop_head_id: usize) -> Vec<usize> {
        let mut loop_latch_ids = Vec::new();
        for (bb_idx, block) in body.blocks().iter().enumerate() {
            match block.terminator.kind {
                TerminatorKind::Goto { target }
                    if (target == loop_head_id && bb_idx > loop_head_id) =>
                {
                    loop_latch_ids.push(bb_idx);
                }
                _ => (),
            }
        }
        loop_latch_ids
    }

    /// We only support closure arguments that are either `copy`` or `move`` of reference of user variables.
    fn is_supported_argument_of_closure(&self, rv: &Rvalue, body: &MutableBody) -> bool {
        let var_debug_info = &body.var_debug_info();
        matches!(rv, Rvalue::Ref(_, _, place) if
        var_debug_info.iter().any(|info|
            matches!(&info.value, VarDebugInfoContents::Place(debug_place) if *place == *debug_place)
        ))
    }

    /// This function transform the function body as described in fn transform.
    /// It is the core of fn transform, and is separated just to avoid code repetition.
    fn transform_body_with_loop(&mut self, tcx: TyCtxt, body: Body) -> (bool, Body) {
        let mut new_body = MutableBody::from(body);
        if !self.replace_first_pat_by_nth_pat(tcx, &mut new_body) {
            // An error has been emitted, so compilation fails. Do not transform the loops.
            return (false, new_body.into());
        }
        // The original loop positions, before new blocks are added to the body.
        let loop_positions = self.get_loop_positions(&new_body, tcx);
        self.loop_modifies_bindings =
            self.find_loop_modifies_bindings(&new_body, tcx, &loop_positions);
        let loop_head_map = self.get_associated_loop_head_hashmap(&new_body, tcx);
        let found_local_list =
            self.move_storagelive_assign_to_loophead(&mut new_body, &loop_head_map);
        let mut contain_loop_contracts: bool = false;

        // Visit basic blocks in control flow order (BFS).
        let mut visited: HashSet<BasicBlockIdx> = HashSet::new();
        let mut queue: VecDeque<BasicBlockIdx> = VecDeque::new();
        // Visit blocks in loops only when there is no blocks in queue.
        let mut loop_queue: VecDeque<BasicBlockIdx> = VecDeque::new();
        queue.push_back(0);

        while let Some(bb_idx) = queue.pop_front().or_else(|| loop_queue.pop_front()) {
            visited.insert(bb_idx);

            let terminator = new_body.blocks()[bb_idx].terminator.clone();

            let is_loop_head = self.transform_bb(tcx, &mut new_body, bb_idx);
            contain_loop_contracts |= is_loop_head;

            // Add successors of the current basic blocks to
            // the visiting queue.
            for to_visit in terminator.successors() {
                if !visited.contains(&to_visit) {
                    if is_loop_head {
                        loop_queue.push_back(to_visit);
                    } else {
                        queue.push_back(to_visit)
                    };
                }
            }
        }
        self.move_storagelive_call_to_loophead(&mut new_body, &loop_head_map, found_local_list);
        self.add_generated_loop_modifies(&new_body, tcx, &loop_positions);
        let callee_changed = self.transform_callee_loop_contracts(tcx, &mut new_body);
        (contain_loop_contracts || callee_changed, new_body.into())
    }

    /// Find the `kani_loop_modifies` binding of the loop modifies clause of each loop (see
    /// `loop_modifies_binding` in library/kani_macros/src/sysroot/loop_contracts), and return it
    /// with the instance of the register function of the loop, so that codegen attaches the clause
    /// to that loop rather than to the next loop latch that it generates. The latch of an inner
    /// loop is generated before the latch of its outer loop, and the latch of a loop that never
    /// iterates (e.g. `loop { break; }`) is not generated at all.
    ///
    /// `#[kani::loop_invariant]` assigns the binding right before its loop, so the binding of a
    /// loop is the last assignment of a `kani_loop_modifies` binding found by walking up the
    /// dominator tree from the loop head. Loops without a loop contract do not stop the walk: one
    /// can be between the binding and the loop (e.g. in a `#[kani::loop_decreases]` expression),
    /// and the binding can be the first statement in the body of a `loop` around the loop, which
    /// is in the head of that loop. The walk stops at the head of another loop with a loop
    /// contract, and at a binding of another loop, and the loops are visited in reverse
    /// postorder, so a loop never takes the binding of a loop before it.
    fn find_loop_modifies_bindings(
        &self,
        body: &MutableBody,
        tcx: TyCtxt,
        loop_positions: &[(usize, usize)],
    ) -> Vec<(Local, Instance)> {
        let binding_locals: HashSet<usize> = body
            .var_debug_info()
            .iter()
            .filter(|info| info.name == "kani_loop_modifies")
            .filter_map(|info| info.local())
            .collect();
        if binding_locals.is_empty() {
            return Vec::new();
        }
        let (immediate_dominators, rpo_number) = Self::immediate_dominators(body);
        let mut loop_heads: Vec<usize> = loop_positions.iter().map(|(head, _)| *head).collect();
        loop_heads.sort_by_key(|head| rpo_number[*head]);

        // The bindings found so far, by their position (block, statement index).
        let mut found: HashSet<(usize, usize)> = HashSet::new();
        let mut bindings = Vec::new();
        for loop_head in loop_heads {
            let Some((register_fn, _)) = self.register_fn(body, tcx, loop_head) else { continue };
            let mut block = Some(loop_head);
            'walk: while let Some(current) = block {
                for (stmt_idx, stmt) in body.blocks()[current].statements.iter().enumerate().rev() {
                    if let StatementKind::Assign(place, _) = &stmt.kind
                        && place.projection.is_empty()
                        && binding_locals.contains(&place.local)
                    {
                        // Either the binding of this loop, or a binding of another loop, after
                        // which the binding of this loop cannot be.
                        if found.insert((current, stmt_idx)) {
                            bindings.push((place.local, register_fn));
                        }
                        break 'walk;
                    }
                }
                // Stop at the head of an enclosing or preceding loop with a loop contract (also
                // one that does not iterate, e.g. `loop { break; }`), before its own binding.
                if current != loop_head && self.is_loop_head(body, tcx, current) {
                    break;
                }
                block = immediate_dominators[current];
            }
        }
        bindings
    }

    /// The immediate dominator of each block that is reachable from the entry block (`None` for
    /// the entry block and the unreachable blocks), computed with the algorithm of Cooper, Harvey
    /// and Kennedy, "A Simple, Fast Dominance Algorithm", and the reverse postorder number of each
    /// block (`usize::MAX` for the unreachable blocks).
    fn immediate_dominators(body: &MutableBody) -> (Vec<Option<usize>>, Vec<usize>) {
        let num_blocks = body.blocks().len();
        // The postorder of the blocks that are reachable from the entry block.
        let mut postorder = Vec::with_capacity(num_blocks);
        let mut visited = vec![false; num_blocks];
        let mut stack: Vec<(usize, usize)> = vec![(0, 0)];
        visited[0] = true;
        while let Some((block, next_successor)) = stack.pop() {
            let successors = body.blocks()[block].terminator.successors();
            if let Some(&successor) = successors.get(next_successor) {
                stack.push((block, next_successor + 1));
                if !visited[successor] {
                    visited[successor] = true;
                    stack.push((successor, 0));
                }
            } else {
                postorder.push(block);
            }
        }
        let mut rpo_number = vec![usize::MAX; num_blocks];
        for (number, block) in postorder.iter().rev().enumerate() {
            rpo_number[*block] = number;
        }
        let mut predecessors = vec![Vec::new(); num_blocks];
        for &block in &postorder {
            for successor in body.blocks()[block].terminator.successors() {
                predecessors[successor].push(block);
            }
        }
        let intersect = |idom: &[Option<usize>], mut a: usize, mut b: usize| {
            while a != b {
                while rpo_number[a] > rpo_number[b] {
                    a = idom[a].unwrap();
                }
                while rpo_number[b] > rpo_number[a] {
                    b = idom[b].unwrap();
                }
            }
            a
        };
        let mut idom: Vec<Option<usize>> = vec![None; num_blocks];
        idom[0] = Some(0);
        let mut changed = true;
        while changed {
            changed = false;
            // All blocks in reverse postorder, except for the entry block.
            for &block in postorder.iter().rev().skip(1) {
                let mut new_idom = None;
                for &pred in &predecessors[block] {
                    if idom[pred].is_some() {
                        new_idom = Some(match new_idom {
                            None => pred,
                            Some(other) => intersect(&idom, pred, other),
                        });
                    }
                }
                if new_idom != idom[block] {
                    idom[block] = new_idom;
                    changed = true;
                }
            }
        }
        idom[0] = None;
        (idom, rpo_number)
    }

    /// Record the locals in [LoopContractPass::generated_loop_locals], and the variables that
    /// `#[kani::loop_invariant]` generates for the loop, in
    /// [LoopContractPass::generated_loop_modifies], so that codegen adds them to the loop
    /// modifies clause of their loop if the user wrote one.
    ///
    /// Such a local is written both before the loop (by the `for` loop rewrite, or by the
    /// initialization that this pass copies to the loop head) and in the loop, so CBMC requires
    /// it to be in the loop's write set. The user cannot name it in a `#[kani::loop_modifies]`
    /// clause: it is the index, a pattern binding or a temporary of the `for` loop rewrite, a
    /// variable generated for `prev`, or a variable or temporary declared in the loop body.
    /// Allowing the loop to write to these locals does not allow it to write to any memory
    /// that is visible outside of the loop, which is still checked against the user's clause.
    ///
    /// The locals are keyed by the instance of the register function that the new loop latch
    /// calls, which is unique to the loop and is what the codegen hook of that call receives
    /// (see `LoopInvariantRegister` in codegen_cprover_gotoc/overrides/hooks.rs), and by the
    /// instance of the body (in case MIR inlining copies the loop into another body). This needs
    /// no change to the body, so later passes do not instrument anything for it, and it does not
    /// depend on the name of a local that MIR optimizations could remove.
    fn add_generated_loop_modifies(
        &mut self,
        body: &MutableBody,
        tcx: TyCtxt,
        loop_positions: &[(usize, usize)],
    ) {
        let mut new_latches: Vec<(usize, usize)> =
            self.new_loop_latches.iter().map(|(head, latch)| (*head, *latch)).collect();
        new_latches.sort();
        // The loops with a contract: their head, latch, register function and id.
        let loops: Vec<(usize, usize, Instance, String, usize)> = new_latches
            .iter()
            .filter_map(|(loop_head, new_latch)| {
                let (register_fn, loop_id) = self.register_fn(body, tcx, *new_latch)?;
                let (_, loop_latch) = loop_positions.iter().find(|(head, _)| head == loop_head)?;
                Some((*loop_head, *loop_latch, register_fn, loop_id, *new_latch))
            })
            .collect();
        for (loop_head, loop_latch, register_fn, loop_id, _) in &loops {
            // The variables generated by `#[kani::loop_invariant]` for this loop that are
            // assigned before the loop and in each iteration: the index of a `for` loop, and the
            // variables for `prev`. Their names start with the loop id, which is unique to the
            // loop. These are the names of the variables, which, unlike the bindings of
            // `#[kani::loop_modifies]` or `#[kani::loop_decreases]`, are borrowed by the loop
            // invariant closure or assigned in the loop, so MIR optimizations keep them.
            let index_name = format!("kani_index{loop_id}");
            let prev_prefix = format!("__kani_prev_var{loop_id}_");
            let mut candidates: Vec<usize> = body
                .var_debug_info()
                .iter()
                .filter(|info| info.name == index_name || info.name.starts_with(&prev_prefix))
                .filter_map(|info| info.local())
                .collect();
            if let Some(locals) = self.generated_loop_locals.get(loop_head) {
                candidates.extend(locals.iter().copied());
            }
            // The locals that the loop contract transformation generates for the loops nested
            // in this one, which this loop writes when it enters them: e.g. the loop invariant
            // closure of an inner loop, or the length of the iterator of an inner `for` loop.
            for (inner_head, inner_end, _, inner_id, inner_latch) in &loops {
                if inner_head == loop_head || !(*loop_head + 1..=*loop_latch).contains(inner_head) {
                    continue;
                }
                candidates.extend(self.generated_locals_of_loop(
                    body,
                    inner_id,
                    *inner_latch,
                    *inner_head + 1..=*inner_end,
                ));
                if let Some(locals) = self.generated_loop_locals.get(inner_head) {
                    candidates.extend(locals.iter().copied());
                }
            }
            // Only keep the locals that the loop writes to, e.g., not a `kaniiter` whose
            // initialization was moved to the head of an outer loop.
            let written = Self::locals_written_in(body, *loop_head + 1..=*loop_latch);
            let mut generated: Vec<usize> = candidates
                .into_iter()
                .filter(|local| written.contains(local))
                // Zero-sized locals cannot be modified, and CBMC does not support them as targets.
                .filter(|local| {
                    !body.locals()[*local]
                        .ty
                        .layout()
                        .is_ok_and(|layout| layout.shape().size.bytes() == 0)
                })
                .collect();
            generated.sort();
            generated.dedup();
            if !generated.is_empty() {
                self.generated_loop_modifies.push((*register_fn, generated));
            }
        }
    }

    /// The locals that `#[kani::loop_invariant]` and this pass generate for the loop with id
    /// `loop_id`, whose new latch is `new_latch`: those whose name contains the loop id (which
    /// all the names it generates for the loop do), and the temporaries that hold the values
    /// that the contract of the loop is made of: the arguments of the call to the register
    /// function (e.g. a reference to the loop invariant closure), its loop modifies binding,
    /// and, transitively, the temporaries that these are computed from (e.g. the closure, or
    /// the references to the targets of the clause), as computed outside of the loop, whose
    /// blocks are `loop_body` (not, e.g., the temporaries of the increment of the index of a
    /// `for` loop, which are local to the loop). Variables of the user are not included, even
    /// if the contract refers to them: they must be in the user's clause.
    fn generated_locals_of_loop(
        &self,
        body: &MutableBody,
        loop_id: &str,
        new_latch: usize,
        loop_body: std::ops::RangeInclusive<usize>,
    ) -> Vec<usize> {
        let names: HashMap<usize, &str> = body
            .var_debug_info()
            .iter()
            .filter_map(|info| info.local().map(|local| (local, info.name.as_str())))
            .collect();
        // Every name `#[kani::loop_invariant]` generates for a loop contains the loop's id, except
        // the bindings of its clauses. Don't match on a `kani_` prefix: user variables can have it.
        let is_generated = |local: usize| match names.get(&local) {
            None => true,
            Some(name) => {
                name.contains(loop_id)
                    || matches!(
                        *name,
                        "kani_loop_modifies"
                            | "kani_callee_loop_modifies"
                            | "kani_loop_decreases"
                            | "__kani_empty_loop_clause"
                    )
            }
        };
        let mut locals: HashSet<usize> = names
            .iter()
            .filter(|(_, name)| name.contains(loop_id))
            .map(|(local, _)| *local)
            .collect();
        let TerminatorKind::Call { func, args, .. } = &body.blocks()[new_latch].terminator.kind
        else {
            return locals.into_iter().collect();
        };
        locals.extend(args.iter().filter_map(|arg| match arg {
            Operand::Copy(place) | Operand::Move(place) => Some(place.local),
            Operand::Constant(_) | Operand::RuntimeChecks(_) => None,
        }));
        if let Ok(func_ty) = func.ty(body.locals())
            && let Some(RigidTy::FnDef(def, fn_args)) = func_ty.kind().rigid().cloned()
            && let Ok(register_fn) = Instance::resolve(def, &fn_args)
        {
            locals.extend(
                self.loop_modifies_bindings
                    .iter()
                    .filter(|(_, instance)| *instance == register_fn)
                    .map(|(binding, _)| *binding),
            );
        }
        // The temporaries that the values of these locals are computed from.
        loop {
            let mut collector = DefinitionLocals { defined: &locals, found: HashSet::new() };
            for (idx, block) in body.blocks().iter().enumerate() {
                if idx != new_latch && !loop_body.contains(&idx) {
                    collector.visit_basic_block(block);
                }
            }
            let new: Vec<usize> = collector
                .found
                .into_iter()
                .filter(|local| !locals.contains(local) && is_generated(*local))
                .collect();
            if new.is_empty() {
                break;
            }
            locals.extend(new);
        }
        locals.into_iter().collect()
    }

    /// The instance of the register function called at the end of `block`, and the suffix
    /// `_<line>_<col>_<line>_<col>` that `#[kani::loop_invariant]` appends to the register
    /// function and to the other names it generates for the loop.
    fn register_fn(
        &self,
        body: &MutableBody,
        tcx: TyCtxt,
        block: usize,
    ) -> Option<(Instance, String)> {
        let TerminatorKind::Call { func, .. } = &body.blocks()[block].terminator.kind else {
            return None;
        };
        let RigidTy::FnDef(fn_def, args) = func.ty(body.locals()).ok()?.kind().rigid()?.clone()
        else {
            return None;
        };
        if KaniAttributes::for_def_id(tcx, fn_def.def_id()).fn_marker()
            != Some(Symbol::intern("kani_register_loop_contract"))
        {
            return None;
        }
        let name = fn_def.name();
        let loop_id = name.rsplit("::").next()?.strip_prefix("kani_register_loop_contract")?;
        Some((Instance::resolve(fn_def, &args).ok()?, loop_id.to_string()))
    }

    /// The locals that are assigned (as the root of the assigned place, or as the destination
    /// of a call) in the given blocks. A write through a pointer, e.g. `(*p).f = ..`, counts as
    /// a write to `p`, which is fine to filter the candidates of a loop.
    fn locals_written_in(
        body: &MutableBody,
        blocks: std::ops::RangeInclusive<usize>,
    ) -> HashSet<usize> {
        let mut written = HashSet::new();
        for block in blocks {
            let Some(block) = body.blocks().get(block) else { continue };
            for stmt in &block.statements {
                if let StatementKind::Assign(place, _) = &stmt.kind {
                    written.insert(place.local);
                }
            }
            if let TerminatorKind::Call { destination, .. } = &block.terminator.kind {
                written.insert(destination.local);
            }
        }
        written
    }

    /// Transform loops with contracts from
    ///    ```ignore
    ///    bb_idx: {
    ///         loop_head_stmts
    ///         _v = kani_register_loop_contract(move args) -> [return: terminator_target];
    ///    }
    ///
    ///    ...
    ///    loop_body_blocks
    ///    ...
    ///
    ///    loop_latch_block: {
    ///         loop_latch_stmts
    ///         goto -> bb_idx;
    ///    }
    ///    ```
    ///    to blocks
    ///    ```ignore
    ///    bb_idx: {
    ///         loop_head_stmts
    ///         _v = true
    ///         goto -> terminator_target
    ///    }
    ///
    ///    ...
    ///    loop_body_blocks
    ///    ...
    ///
    ///    loop_latch_block: {
    ///         loop_latch_stmts
    ///         goto -> bb_new_loop_latch;
    ///    }
    ///
    ///    bb_new_loop_latch: {
    ///         loop_head_body
    ///         _v = kani_register_loop_contract(move args) -> [return: terminator_target];
    ///    }
    ///    ```
    fn transform_bb(&mut self, tcx: TyCtxt, new_body: &mut MutableBody, bb_idx: usize) -> bool {
        let terminator = new_body.blocks()[bb_idx].terminator.clone();
        let mut contain_loop_contracts = false;

        // Redirect loop latches to the new latches.
        if let TerminatorKind::Goto { target: terminator_target } = &terminator.kind
            && self.new_loop_latches.contains_key(terminator_target)
        {
            new_body.replace_terminator(
                &SourceInstruction::Terminator { bb: bb_idx },
                Terminator {
                    kind: TerminatorKind::Goto { target: self.new_loop_latches[terminator_target] },
                    source_info: synthetic_source_info(terminator.source_info.span),
                },
            );
        }

        if let TerminatorKind::SwitchInt { discr, targets } = &terminator.kind {
            let new_branches: Vec<_> = targets
                .branches()
                .map(|(a, b)| {
                    if self.new_loop_latches.contains_key(&b) {
                        (a, self.new_loop_latches[&b])
                    } else {
                        (a, b)
                    }
                })
                .collect();

            let new_otherwise = if self.new_loop_latches.contains_key(&targets.otherwise()) {
                self.new_loop_latches[&targets.otherwise()]
            } else {
                targets.otherwise()
            };

            let new_targets = SwitchTargets::new(new_branches, new_otherwise);
            new_body.replace_terminator(
                &SourceInstruction::Terminator { bb: bb_idx },
                Terminator {
                    kind: TerminatorKind::SwitchInt { discr: discr.clone(), targets: new_targets },
                    source_info: synthetic_source_info(terminator.source_info.span),
                },
            );
        }

        // Transform loop heads with loop contracts.
        if let TerminatorKind::Call {
            func: terminator_func,
            args: terminator_args,
            destination: terminator_destination,
            target: terminator_target,
            unwind: terminator_unwind,
        } = &terminator.kind
        {
            // Get the function signature of the terminator call.
            let Some(RigidTy::FnDef(fn_def, genarg)) = terminator_func
                .ty(new_body.locals())
                .ok()
                .map(|fn_ty| fn_ty.kind().rigid().unwrap().clone())
            else {
                return false;
            };

            // The basic blocks end with register functions are loop head blocks.
            if KaniAttributes::for_def_id(tcx, fn_def.def_id()).fn_marker()
                == Some(Symbol::intern("kani_register_loop_contract"))
                && matches!(&terminator_args[1], Operand::Constant(op) if op.const_.eval_target_usize().unwrap() == 0)
            {
                let loop_termination_block_id = *new_body.blocks()[terminator_target.unwrap()]
                    .terminator
                    .clone()
                    .successors()
                    .first()
                    .unwrap();
                let loop_latch_ids = self.get_all_loop_latch_ids(new_body, bb_idx);
                for loop_latch_id in loop_latch_ids {
                    self.move_storagedead(new_body, loop_latch_id, loop_termination_block_id);
                }

                // Check if the MIR satisfy the assumptions of this transformation.
                if !new_body.blocks()[terminator_target.unwrap()].statements.is_empty()
                    || !matches!(
                        new_body.blocks()[terminator_target.unwrap()].terminator.kind,
                        TerminatorKind::SwitchInt { .. }
                    )
                {
                    unreachable!(
                        "The assumptions for loop-contracts transformation are violated by some other transformation. \
                    Please report github.com/model-checking/kani/issues/new?template=bug_report.md"
                    );
                }
                let GenericArgKind::Type(arg_ty) = genarg.0[0] else { return false };
                // The generic args of the closure of the invariant are the generic args of the
                // function that contains the loop, followed by the closure kind, the closure
                // signature as a function pointer and the tuple of the captures (see `ClosureArgs`
                // in rustc). Take the captures from the rustc internal type: the generic args of
                // the function may be function pointers too.
                let rustc_middle::ty::TyKind::Closure(_, closure_args) =
                    rustc_internal::internal(tcx, arg_ty).kind()
                else {
                    unreachable!(
                        "The loop invariant register function expects a closure. \
                        Please report github.com/model-checking/kani/issues/new?template=bug_report.md"
                    );
                };
                let rustc_middle::ty::TyKind::Tuple(captures) =
                    closure_args.as_closure().tupled_upvars_ty().kind()
                else {
                    unreachable!(
                        "The loop invariant closure captures must be a tuple. \
                        Please report github.com/model-checking/kani/issues/new?template=bug_report.md"
                    );
                };
                // Check if the invariant involves any local variable
                if !captures.is_empty() {
                    let ori_condition_bb_idx =
                        new_body.blocks()[terminator_target.unwrap()].terminator.successors()[1];
                    self.make_invariant_closure_alive(new_body, ori_condition_bb_idx);
                }

                contain_loop_contracts = true;

                // Collect supported vars assigned in the block.
                // And check if all arguments of the closure is supported.
                let mut supported_vars: Vec<usize> = Vec::new();
                // All user variables are support
                supported_vars.extend(new_body.var_debug_info().iter().filter_map(|info| {
                    match &info.value {
                        VarDebugInfoContents::Place(debug_place) => Some(debug_place.local),
                        _ => None,
                    }
                }));

                // For each assignment in the loop head block,
                // if it assigns to the closure place, we check if all arguments are supported;
                // if it assigns to other places, we cache if the assigned places are supported.
                for stmt in &new_body.blocks()[bb_idx].statements {
                    if let StatementKind::Assign(place, rvalue) = &stmt.kind {
                        match rvalue {
                            Rvalue::Ref(_,_,rplace) | Rvalue::CopyForDeref(rplace) | Rvalue::Use(Operand::Copy(rplace), _) => {
                                if supported_vars.contains(&rplace.local) {
                                    supported_vars.push(place.local);
                                } }
                            Rvalue::Aggregate(AggregateKind::Closure(..), closure_args) => {
                                if closure_args.iter().any(|arg| !matches!(arg, Operand::Copy(arg_place) | Operand::Move(arg_place) if supported_vars.contains(&arg_place.local))) {
                                    unreachable!(
                                            "The loop invariant support only reference of user variables. The provided invariants contain unsupported dereference. \
                                            Please report github.com/model-checking/kani/issues/new?template=bug_report.md"
                                        );
                                }
                            }
                            _ => {
                                if self.is_supported_argument_of_closure(rvalue, new_body) {
                                    supported_vars.push(place.local);
                                }
                            }
                        }
                    }
                }

                // Replace the original loop head block
                // ```ignore
                // bb_idx: {
                //          loop_head_stmts
                //          _v = kani_register_loop_contract(move args) -> [return: terminator_target];
                // }
                // ```
                // with
                // ```ignore
                // bb_idx: {
                //          loop_head_stmts
                //          _v = true;
                //          goto -> terminator_target
                // }
                // ```
                new_body.assign_to(
                    terminator_destination.clone(),
                    Rvalue::Use(
                        Operand::Constant(ConstOperand {
                            span: terminator.source_info.span,
                            user_ty: None,
                            const_: MirConst::from_bool(true),
                        }),
                        WithRetag::No,
                    ),
                    &mut SourceInstruction::Terminator { bb: bb_idx },
                    InsertPosition::Before,
                );
                let new_latch_block = self.get_loop_head_block(&new_body.blocks()[bb_idx]);

                // Insert a new basic block as the loop latch block, and later redirect
                // all latches to the new loop latch block.
                // -----
                // bb_new_loop_latch: {
                //    _v = kani_register_loop_contract(move args) -> [return: terminator_target];
                // }
                new_body.insert_bb(
                    new_latch_block,
                    &mut SourceInstruction::Terminator { bb: bb_idx },
                    InsertPosition::After,
                );
                // Update the argument `transformed` to 1 to avoid double transformation.
                let new_args = vec![
                    terminator_args[0].clone(),
                    Operand::Constant(ConstOperand {
                        span: terminator.source_info.span,
                        user_ty: None,
                        const_: MirConst::try_from_uint(1, UintTy::Usize).unwrap(),
                    }),
                ];
                new_body.replace_terminator(
                    &SourceInstruction::Terminator { bb: new_body.blocks().len() - 1 },
                    Terminator {
                        kind: TerminatorKind::Call {
                            func: terminator_func.clone(),
                            args: new_args,
                            destination: terminator_destination.clone(),
                            target: *terminator_target,
                            unwind: *terminator_unwind,
                        },
                        source_info: synthetic_source_info(terminator.source_info.span),
                    },
                );
                new_body.replace_terminator(
                    &SourceInstruction::Terminator { bb: bb_idx },
                    Terminator {
                        kind: TerminatorKind::Goto { target: terminator_target.unwrap() },
                        source_info: synthetic_source_info(terminator.source_info.span),
                    },
                );
                // Cache the new loop latch.
                self.new_loop_latches.insert(bb_idx, new_body.blocks().len() - 1);
            }
        }
        contain_loop_contracts
    }
}

/// Collects the locals that the assignments to the locals of `defined` use (see
/// [LoopContractPass::generated_locals_of_loop]).
struct DefinitionLocals<'a> {
    defined: &'a HashSet<usize>,
    found: HashSet<usize>,
}

impl MirVisitor for DefinitionLocals<'_> {
    fn visit_statement(&mut self, stmt: &Statement, location: Location) {
        if let StatementKind::Assign(place, rvalue) = &stmt.kind
            && self.defined.contains(&place.local)
        {
            self.visit_rvalue(rvalue, location);
        }
    }

    fn visit_terminator(&mut self, term: &Terminator, location: Location) {
        // Only the calls that define one of the locals (e.g. `_x = f(..)`).
        if let TerminatorKind::Call { func, args, destination, .. } = &term.kind
            && self.defined.contains(&destination.local)
        {
            self.visit_operand(func, location);
            for arg in args {
                self.visit_operand(arg, location);
            }
        }
    }

    fn visit_local(&mut self, local: &Local, _ptx: PlaceContext, _location: Location) {
        self.found.insert(*local);
    }
}

/// Natural loop `(head, body_blocks, latch_blocks)` computed from CFG dominators.
type NaturalLoop = (BasicBlockIdx, HashSet<BasicBlockIdx>, Vec<BasicBlockIdx>);

/// Computes natural loops reachable from `bb = 0` via Cooper-Harvey-Kennedy immediate dominators.
fn find_natural_loops(blocks: &[BasicBlock]) -> Vec<NaturalLoop> {
    let n = blocks.len();
    if n == 0 {
        return Vec::new();
    }

    // Reverse postorder from entry block 0.
    let mut visited = vec![false; n];
    let mut postorder = Vec::with_capacity(n);
    let mut stack: Vec<(BasicBlockIdx, usize)> = vec![(0, 0)];
    visited[0] = true;
    while let Some((bb, idx)) = stack.last_mut() {
        let succs = blocks[*bb].terminator.successors();
        if *idx < succs.len() {
            let next = succs[*idx];
            *idx += 1;
            if next < n && !visited[next] {
                visited[next] = true;
                stack.push((next, 0));
            }
        } else {
            let finished = stack.pop().unwrap().0;
            postorder.push(finished);
        }
    }
    postorder.reverse();
    let rpo = postorder;

    let mut rpo_num = vec![usize::MAX; n];
    for (i, &bb) in rpo.iter().enumerate() {
        rpo_num[bb] = i;
    }

    let mut preds = vec![Vec::new(); n];
    for &bb in &rpo {
        for succ in blocks[bb].terminator.successors() {
            if succ < n && rpo_num[succ] != usize::MAX {
                preds[succ].push(bb);
            }
        }
    }

    let intersect = |idom: &[Option<BasicBlockIdx>], mut a: usize, mut b: usize| {
        while a != b {
            while rpo_num[a] > rpo_num[b] {
                a = idom[a].unwrap();
            }
            while rpo_num[b] > rpo_num[a] {
                b = idom[b].unwrap();
            }
        }
        a
    };

    let mut idom: Vec<Option<BasicBlockIdx>> = vec![None; n];
    idom[rpo[0]] = Some(rpo[0]);
    let mut changed = true;
    while changed {
        changed = false;
        for &bb in rpo.iter().skip(1) {
            let mut new_idom = None;
            for &p in &preds[bb] {
                if idom[p].is_some() {
                    new_idom = Some(match new_idom {
                        None => p,
                        Some(other) => intersect(&idom, p, other),
                    });
                }
            }
            if new_idom != idom[bb] {
                idom[bb] = new_idom;
                changed = true;
            }
        }
    }
    idom[rpo[0]] = None;

    let dominates = |dom: BasicBlockIdx, mut node: BasicBlockIdx| -> bool {
        loop {
            if node == dom {
                return true;
            }
            match idom[node] {
                Some(parent) => node = parent,
                None => return false,
            }
        }
    };

    let mut loops_by_head: HashMap<BasicBlockIdx, (HashSet<BasicBlockIdx>, Vec<BasicBlockIdx>)> =
        HashMap::new();
    for &u in &rpo {
        for succ in blocks[u].terminator.successors() {
            if succ < n && rpo_num[succ] != usize::MAX && dominates(succ, u) {
                let entry =
                    loops_by_head.entry(succ).or_insert_with(|| (HashSet::new(), Vec::new()));
                entry.1.push(u);
                entry.0.insert(succ);
                let mut work = vec![u];
                while let Some(cur) = work.pop() {
                    if entry.0.insert(cur) {
                        for &p in &preds[cur] {
                            if !entry.0.contains(&p) {
                                work.push(p);
                            }
                        }
                    }
                }
            }
        }
    }

    let mut result: Vec<NaturalLoop> = loops_by_head
        .into_iter()
        .map(|(head, (body_blocks, latches))| (head, body_blocks, latches))
        .collect();
    result.sort_by_key(|(head, _, _)| rpo_num[*head]);
    result
}

/// Returns true iff `instance` contains a natural loop or transitively calls a normal-ABI
/// function (within `depth` hops) that contains a natural loop.
fn callee_reaches_loop(
    tcx: TyCtxt,
    instance: Instance,
    depth: usize,
    visited: &mut HashSet<Instance>,
) -> bool {
    if !visited.insert(instance) {
        return false;
    }
    let Some(body) = instance_body(tcx, instance) else {
        return false;
    };
    if body.spread_arg().is_some() {
        return false;
    }
    if !find_natural_loops(&body.blocks).is_empty() {
        return true;
    }
    if depth == 0 {
        return false;
    }
    for block in &body.blocks {
        if let TerminatorKind::Call { func, .. } = &block.terminator.kind
            && let Ok(fn_ty) = func.ty(body.locals())
            && let TyKind::RigidTy(RigidTy::FnDef(def, args)) = fn_ty.kind()
            && let Ok(callee) = Instance::resolve(def, &args)
            && callee_reaches_loop(tcx, callee, depth - 1, visited)
        {
            return true;
        }
    }
    false
}

fn remap_place(place: &mut Place, local_map: &[Local]) {
    place.local = local_map[place.local];
    for elem in &mut place.projection {
        if let ProjectionElem::Index(idx) = elem {
            *idx = local_map[*idx];
        }
    }
}

fn remap_operand(op: &mut Operand, local_map: &[Local]) {
    match op {
        Operand::Copy(p) | Operand::Move(p) => remap_place(p, local_map),
        Operand::Constant(_) | Operand::RuntimeChecks(_) => {}
    }
}

fn remap_rvalue(rv: &mut Rvalue, local_map: &[Local]) {
    match rv {
        Rvalue::AddressOf(_, p)
        | Rvalue::CopyForDeref(p)
        | Rvalue::Discriminant(p)
        | Rvalue::Len(p)
        | Rvalue::Ref(_, _, p)
        | Rvalue::Reborrow(_, _, p) => remap_place(p, local_map),
        Rvalue::Aggregate(_, ops) => {
            for op in ops {
                remap_operand(op, local_map);
            }
        }
        Rvalue::BinaryOp(_, lhs, rhs) | Rvalue::CheckedBinaryOp(_, lhs, rhs) => {
            remap_operand(lhs, local_map);
            remap_operand(rhs, local_map);
        }
        Rvalue::Cast(_, op, _)
        | Rvalue::Repeat(op, _)
        | Rvalue::UnaryOp(_, op)
        | Rvalue::Use(op, _) => remap_operand(op, local_map),
        Rvalue::ThreadLocalRef(_) => {}
    }
}

fn remap_statement(stmt: &mut Statement, local_map: &[Local]) {
    stmt.source_info.scope = 0;
    match &mut stmt.kind {
        StatementKind::Assign(p, rv) => {
            remap_place(p, local_map);
            remap_rvalue(rv, local_map);
        }
        StatementKind::FakeRead(_, p)
        | StatementKind::SetDiscriminant { place: p, .. }
        | StatementKind::PlaceMention(p)
        | StatementKind::AscribeUserType { place: p, .. } => remap_place(p, local_map),
        StatementKind::StorageLive(l)
        | StatementKind::StorageDead(l)
        | StatementKind::StorageAlloc(l) => {
            *l = local_map[*l];
        }
        StatementKind::Intrinsic(NonDivergingIntrinsic::Assume(op)) => {
            remap_operand(op, local_map);
        }
        StatementKind::Intrinsic(NonDivergingIntrinsic::CopyNonOverlapping(
            CopyNonOverlapping { src, dst, count },
        )) => {
            remap_operand(src, local_map);
            remap_operand(dst, local_map);
            remap_operand(count, local_map);
        }
        StatementKind::Coverage(_) | StatementKind::ConstEvalCounter | StatementKind::Nop => {}
    }
}

fn remap_unwind(
    unwind: &mut UnwindAction,
    bb_map: &[BasicBlockIdx],
    continued_unwind: UnwindAction,
) {
    match unwind {
        // A cleanup block inside the callee runs first; its `Resume` is remapped to the caller's
        // unwind continuation (possibly via the inlined frame cleanup block).
        UnwindAction::Cleanup(bb) => *bb = bb_map[*bb],
        UnwindAction::Continue => *unwind = continued_unwind,
        UnwindAction::Unreachable | UnwindAction::Terminate => {}
    }
}

fn redirect_edge(term: &mut Terminator, from_target: BasicBlockIdx, to_target: BasicBlockIdx) {
    match &mut term.kind {
        TerminatorKind::Goto { target }
        | TerminatorKind::Drop { target, .. }
        | TerminatorKind::Assert { target, .. } => {
            if *target == from_target {
                *target = to_target;
            }
        }
        TerminatorKind::Call { target: Some(target), .. } => {
            if *target == from_target {
                *target = to_target;
            }
        }
        TerminatorKind::SwitchInt { targets, .. } => {
            let new_branches: Vec<_> = targets
                .branches()
                .map(|(v, b)| (v, if b == from_target { to_target } else { b }))
                .collect();
            let new_otherwise =
                if targets.otherwise() == from_target { to_target } else { targets.otherwise() };
            *targets = SwitchTargets::new(new_branches, new_otherwise);
        }
        _ => {}
    }
}

/// Inlines the `TerminatorKind::Call` at `call_bb` into `body`, returning the newly added
/// `(inlined_bbs, inlined_locals)` on success.
fn call_uses_transformed_callee(
    tcx: TyCtxt,
    body: &MutableBody,
    stubs: &Stubs,
    call_bb: BasicBlockIdx,
) -> bool {
    let TerminatorKind::Call { func, .. } = &body.blocks()[call_bb].terminator.kind else {
        return false;
    };
    let Ok(fn_ty) = func.ty(body.locals()) else {
        return false;
    };
    let TyKind::RigidTy(RigidTy::FnDef(def, fn_args)) = fn_ty.kind() else {
        return false;
    };
    if stubs.contains_key(&def) || KaniAttributes::for_def_id(tcx, def.def_id()).has_contract() {
        return true;
    }
    if let Ok(callee) = Instance::resolve(def, &fn_args) {
        if KaniAttributes::for_def_id(tcx, callee.def.def_id()).has_contract() {
            return true;
        }
        if let TyKind::RigidTy(RigidTy::FnDef(resolved_def, _)) = callee.ty().kind()
            && (stubs.contains_key(&resolved_def)
                || KaniAttributes::for_def_id(tcx, resolved_def.def_id()).has_contract())
        {
            return true;
        }
    }
    false
}

fn inline_call_in_body(
    tcx: TyCtxt,
    body: &mut MutableBody,
    call_bb: BasicBlockIdx,
    stubs: &Stubs,
) -> Option<(Vec<BasicBlockIdx>, Vec<Local>)> {
    let call_term = body.blocks()[call_bb].terminator.clone();
    let TerminatorKind::Call {
        func,
        args,
        destination,
        target: caller_target,
        unwind: caller_unwind,
    } = call_term.kind
    else {
        return None;
    };
    let fn_ty = func.ty(body.locals()).ok()?;
    let TyKind::RigidTy(RigidTy::FnDef(def, fn_args)) = fn_ty.kind() else {
        return None;
    };
    // Inlining raw MIR would bypass the callee's stub or function-contract transformation.
    if call_uses_transformed_callee(tcx, body, stubs, call_bb) {
        return None;
    }
    let callee = Instance::resolve(def, &fn_args).ok()?;
    let callee_body = instance_body(tcx, callee)?;
    // Apply extern-function stub replacements to the imported body before copying its blocks.
    let mut extern_stubs = ExternFnStubPass::new(stubs);
    let (_, callee_body) = extern_stubs.transform(tcx, callee_body, callee);
    if callee_body.spread_arg().is_some() || callee_body.blocks.is_empty() {
        return None;
    }

    let expected_args = callee_body.arg_locals().len();
    let call_span = call_term.source_info.span;

    // Allocate fresh locals in `body` for every local in `callee_body`.
    let mut local_map = Vec::with_capacity(callee_body.locals().len());
    for ldecl in callee_body.locals() {
        let new_l = body.new_local(ldecl.ty, ldecl.span, ldecl.mutability);
        local_map.push(new_l);
    }
    // The return place (`_0`) and parameters (`_1..=_expected_args`) rely on function
    // entry/return to start and end their storage in the original body. Inline them as caller
    // locals with explicit `StorageLive`/`StorageDead` markers so dangling references to inlined
    // parameters are detected as dead after the call returns or unwinds.
    let header_locals: Vec<Local> =
        local_map.iter().take(expected_args.saturating_add(1)).copied().collect();

    // Reserve indices for all callee basic blocks. If unwinding can continue in the caller, add a
    // cleanup block for the inlined frame after the callee blocks.
    let base_bb = body.blocks().len();
    let callee_bb_count = callee_body.blocks.len();
    let bb_map: Vec<BasicBlockIdx> = (0..callee_bb_count).map(|i| base_bb + i).collect();
    let frame_unwind_bb = base_bb + callee_bb_count;
    let needs_frame_cleanup =
        matches!(caller_unwind, UnwindAction::Cleanup(_) | UnwindAction::Continue);
    let continued_unwind =
        if needs_frame_cleanup { UnwindAction::Cleanup(frame_unwind_bb) } else { caller_unwind };

    // Push remapped callee basic blocks.
    for mut block in callee_body.blocks {
        for stmt in &mut block.statements {
            remap_statement(stmt, &local_map);
        }
        block.terminator.source_info.scope = 0;
        let term_span = block.terminator.source_info.span;
        match &mut block.terminator.kind {
            TerminatorKind::Goto { target } => *target = bb_map[*target],
            TerminatorKind::SwitchInt { discr, targets } => {
                remap_operand(discr, &local_map);
                let new_branches: Vec<_> =
                    targets.branches().map(|(v, b)| (v, bb_map[b])).collect();
                let new_otherwise = bb_map[targets.otherwise()];
                *targets = SwitchTargets::new(new_branches, new_otherwise);
            }
            TerminatorKind::Drop { place, target, unwind } => {
                remap_place(place, &local_map);
                *target = bb_map[*target];
                remap_unwind(unwind, &bb_map, continued_unwind);
            }
            TerminatorKind::Call { func, args, destination, target, unwind } => {
                remap_operand(func, &local_map);
                for arg in args {
                    remap_operand(arg, &local_map);
                }
                remap_place(destination, &local_map);
                if let Some(t) = target {
                    *t = bb_map[*t];
                }
                remap_unwind(unwind, &bb_map, continued_unwind);
            }
            TerminatorKind::Assert { cond, target, unwind, .. } => {
                remap_operand(cond, &local_map);
                *target = bb_map[*target];
                remap_unwind(unwind, &bb_map, continued_unwind);
            }
            TerminatorKind::Return => {
                block.statements.push(Statement {
                    kind: StatementKind::Assign(
                        destination.clone(),
                        Rvalue::Use(Operand::Move(Place::from(local_map[0])), WithRetag::No),
                    ),
                    source_info: synthetic_source_info(term_span),
                });
                if caller_target.is_some() {
                    for &local in header_locals.iter().rev() {
                        block.statements.push(Statement {
                            kind: StatementKind::StorageDead(local),
                            source_info: synthetic_source_info(term_span),
                        });
                    }
                }
                block.terminator.kind = match caller_target {
                    Some(t) => TerminatorKind::Goto { target: t },
                    None => TerminatorKind::Unreachable,
                };
            }
            TerminatorKind::Resume => {
                if needs_frame_cleanup {
                    block.terminator.kind = TerminatorKind::Goto { target: frame_unwind_bb };
                }
            }
            TerminatorKind::Abort
            | TerminatorKind::Unreachable
            | TerminatorKind::InlineAsm { .. } => {}
        }
        body.push_raw_bb(block);
    }
    if needs_frame_cleanup {
        let unwind_stmts: Vec<Statement> = header_locals
            .iter()
            .rev()
            .map(|&local| Statement {
                kind: StatementKind::StorageDead(local),
                source_info: synthetic_source_info(call_span),
            })
            .collect();
        let cleanup_target = match caller_unwind {
            UnwindAction::Cleanup(bb) => TerminatorKind::Goto { target: bb },
            UnwindAction::Continue => TerminatorKind::Resume,
            UnwindAction::Unreachable | UnwindAction::Terminate => unreachable!(),
        };
        body.push_raw_bb(BasicBlock {
            statements: unwind_stmts,
            terminator: Terminator {
                kind: cleanup_target,
                source_info: synthetic_source_info(call_span),
            },
        });
    }

    // Bind call arguments into callee parameter locals at the end of `call_bb`, then jump to callee entry.
    let mut call_stmts = body.blocks()[call_bb].statements.clone();
    for &local in &header_locals {
        call_stmts.push(Statement {
            kind: StatementKind::StorageLive(local),
            source_info: synthetic_source_info(call_span),
        });
    }
    let is_closure_call =
        tcx.is_closure_like(rustc_internal::internal(tcx, callee.def.def_id())) && args.len() == 2;
    if is_closure_call
        && let Ok(tup_ty) = args[1].ty(body.locals())
        && let TyKind::RigidTy(RigidTy::Tuple(elem_tys)) = tup_ty.kind()
        && elem_tys.len() + 1 == expected_args
    {
        // Rust-call ABI for closures: `args[0]` is `&[mut] closure`, `args[1]` is a tuple of
        // arguments to be unpacked into `local_map[2..]`.
        call_stmts.push(Statement {
            kind: StatementKind::Assign(
                Place::from(local_map[1]),
                Rvalue::Use(args[0].clone(), WithRetag::No),
            ),
            source_info: synthetic_source_info(call_span),
        });
        if !elem_tys.is_empty() {
            let tup_local = body.new_local(tup_ty, call_span, Mutability::Mut);
            call_stmts.push(Statement {
                kind: StatementKind::StorageLive(tup_local),
                source_info: synthetic_source_info(call_span),
            });
            call_stmts.push(Statement {
                kind: StatementKind::Assign(
                    Place::from(tup_local),
                    Rvalue::Use(args[1].clone(), WithRetag::No),
                ),
                source_info: synthetic_source_info(call_span),
            });
            for (i, elem_ty) in elem_tys.into_iter().enumerate() {
                call_stmts.push(Statement {
                    kind: StatementKind::Assign(
                        Place::from(local_map[2 + i]),
                        Rvalue::Use(
                            Operand::Move(Place {
                                local: tup_local,
                                projection: vec![ProjectionElem::Field(i, elem_ty)],
                            }),
                            WithRetag::No,
                        ),
                    ),
                    source_info: synthetic_source_info(call_span),
                });
            }
            call_stmts.push(Statement {
                kind: StatementKind::StorageDead(tup_local),
                source_info: synthetic_source_info(call_span),
            });
        }
    } else {
        for (idx, arg) in args.into_iter().enumerate() {
            let param_local = local_map[1 + idx];
            call_stmts.push(Statement {
                kind: StatementKind::Assign(
                    Place::from(param_local),
                    Rvalue::Use(arg, WithRetag::No),
                ),
                source_info: synthetic_source_info(call_span),
            });
        }
    }
    body.replace_statements(&SourceInstruction::Terminator { bb: call_bb }, call_stmts);
    body.replace_terminator(
        &SourceInstruction::Terminator { bb: call_bb },
        Terminator {
            kind: TerminatorKind::Goto { target: bb_map[0] },
            source_info: synthetic_source_info(call_span),
        },
    );

    Some((bb_map, local_map))
}

/// Returns true iff `ty` is a closure whose captured upvars are all references (`&T` / `&mut T`),
/// zero-sized types, or recursively immutable-upvar closures, and whose `FnMut::call_mut` body
/// never mutates its own capture slots directly (only dereferences through them).
///
/// For such closures, passing `&mut copy_of_f` to `FnMut::call_mut` inside a contracted loop is
/// semantically identical to passing `&mut f`, while preventing CBMC from havocking the closure's
/// captured reference fields to invalid/NULL pointers.
fn closure_captures_are_immutable(tcx: TyCtxt, ty: Ty, depth: usize) -> bool {
    if depth > 8 {
        return false;
    }
    let internal_ty = rustc_internal::internal(tcx, ty);
    if let TyKind::RigidTy(RigidTy::Adt(stable_adt, stable_args)) = ty.kind() {
        // Also recognize transparent single-field closure wrappers such as `core::iter::FromFn<F>`
        // or `core::iter::RepeatWith<F>` whose sole non-ZST field is an immutable-upvar closure
        // (and which have no `Drop` impl).
        let internal_adt = rustc_internal::internal(tcx, stable_adt);
        if !internal_adt.is_struct() || internal_adt.has_dtor(tcx) {
            return false;
        }
        let Some(variant) = stable_adt.variants_iter().next() else {
            return false;
        };
        let mut closure_field_count = 0usize;
        for field in variant.fields() {
            let fty = rustc_public::CrateDefType::ty_with_args(&field, &stable_args);
            if fty.layout().is_ok_and(|l| l.shape().is_sized() && l.shape().size.bytes() == 0) {
                continue;
            }
            if closure_captures_are_immutable(tcx, fty, depth + 1) {
                closure_field_count += 1;
            } else {
                return false;
            }
        }
        return closure_field_count == 1;
    }
    let rustc_middle::ty::TyKind::Closure(def_id, args) = internal_ty.kind() else {
        return false;
    };
    let rustc_middle::ty::TyKind::Tuple(upvars) = args.as_closure().tupled_upvars_ty().kind()
    else {
        return false;
    };
    let all_upvars_ok = upvars.iter().all(|u| {
        let stable_u = rustc_internal::stable(u);
        if stable_u.layout().is_ok_and(|l| l.shape().is_sized() && l.shape().size.bytes() == 0) {
            return true;
        }
        match stable_u.kind() {
            TyKind::RigidTy(RigidTy::Ref(..)) => true,
            TyKind::RigidTy(RigidTy::Closure(..)) => {
                closure_captures_are_immutable(tcx, stable_u, depth + 1)
            }
            _ => false,
        }
    });
    if !all_upvars_ok {
        return false;
    }
    // Verify the closure body never reassigns any capture field of `*self` (`local 1`) directly.
    let internal_inst = rustc_middle::ty::Instance::resolve_closure(
        tcx,
        def_id,
        args,
        rustc_middle::ty::ClosureKind::FnMut,
    );
    let stable_inst = rustc_internal::stable(internal_inst);
    let Some(body) = instance_body(tcx, stable_inst) else {
        return false;
    };
    let mutates_self_field = |p: &Place| -> bool {
        if p.local != 1 {
            return false;
        }
        // `(*_1).field = ...` (no second Deref before the write) mutates a capture slot.
        // `*((*_1).field) = ...` (a second Deref exists) only mutates the pointee.
        let deref_count =
            p.projection.iter().filter(|e| matches!(e, ProjectionElem::Deref)).count();
        deref_count <= 1
    };
    let mut nested_closure_mut_borrows: HashSet<Local> = HashSet::new();
    for block in &body.blocks {
        for stmt in &block.statements {
            if let StatementKind::Assign(lhs, rv) = &stmt.kind {
                if mutates_self_field(lhs) {
                    return false;
                }
                if let Rvalue::Ref(_, BorrowKind::Mut { .. }, rhs)
                | Rvalue::AddressOf(RawPtrKind::Mut, rhs) = rv
                    && mutates_self_field(rhs)
                {
                    // Only tentatively accept `&mut (*_1).inner` into a plain local when `inner`
                    // is a nested immutable closure; we verify below that this borrow is used
                    // exclusively as the receiver of a closure invocation (not e.g. `mem::swap`).
                    let rhs_ok = lhs.projection.is_empty()
                        && rhs.ty(body.locals()).ok().is_some_and(|rty| {
                            matches!(rty.kind(), TyKind::RigidTy(RigidTy::Closure(..)))
                        });
                    if !rhs_ok || !nested_closure_mut_borrows.insert(lhs.local) {
                        return false;
                    }
                }
            }
        }
        if let TerminatorKind::Call { destination, .. } = &block.terminator.kind
            && mutates_self_field(destination)
        {
            return false;
        }
    }
    if !nested_closure_mut_borrows.is_empty() {
        struct NestedBorrowUseChecker<'a, 'tcx> {
            tcx: TyCtxt<'tcx>,
            body: &'a Body,
            borrows: &'a HashSet<Local>,
            def_seen: HashSet<Local>,
            bad: bool,
        }
        impl MirVisitor for NestedBorrowUseChecker<'_, '_> {
            fn visit_statement(&mut self, stmt: &Statement, location: Location) {
                if matches!(
                    stmt.kind,
                    StatementKind::StorageLive(_)
                        | StatementKind::StorageDead(_)
                        | StatementKind::Nop
                ) {
                    return;
                }
                if let StatementKind::Assign(lhs, rv) = &stmt.kind
                    && lhs.projection.is_empty()
                    && self.borrows.contains(&lhs.local)
                    && self.def_seen.insert(lhs.local)
                {
                    // Check the RHS so a borrow cannot reference itself or another tracked borrow.
                    self.visit_rvalue(rv, location);
                    return;
                }
                self.super_statement(stmt, location);
            }

            fn visit_terminator(&mut self, term: &Terminator, location: Location) {
                if let TerminatorKind::Call { func, args, destination, .. } = &term.kind {
                    let is_closure_call = func.ty(self.body.locals()).ok().is_some_and(|fty| {
                        let TyKind::RigidTy(RigidTy::FnDef(def, fn_args)) = fty.kind() else {
                            return false;
                        };
                        Instance::resolve(def, &fn_args).ok().is_some_and(|inst| {
                            self.tcx.is_closure_like(rustc_internal::internal(
                                self.tcx,
                                inst.def.def_id(),
                            ))
                        })
                    });
                    if is_closure_call {
                        self.visit_operand(func, location);
                        if self.borrows.contains(&destination.local)
                            || destination.projection.iter().any(|pe| {
                                matches!(pe, ProjectionElem::Index(l) if self.borrows.contains(l))
                            })
                        {
                            self.bad = true;
                        }
                        for (i, arg) in args.iter().enumerate() {
                            if i == 0
                                && let Operand::Copy(p) | Operand::Move(p) = arg
                                && p.projection.is_empty()
                                && self.borrows.contains(&p.local)
                            {
                                continue;
                            }
                            self.visit_operand(arg, location);
                        }
                        return;
                    }
                }
                self.super_terminator(term, location);
            }

            fn visit_local(&mut self, local: &Local, _ptx: PlaceContext, _loc: Location) {
                if self.borrows.contains(local) {
                    self.bad = true;
                }
            }
        }
        let mut checker = NestedBorrowUseChecker {
            tcx,
            body: &body,
            borrows: &nested_closure_mut_borrows,
            def_seen: HashSet::new(),
            bad: false,
        };
        checker.visit_body(&body);
        if checker.bad {
            return false;
        }
    }
    true
}

fn body_blocks_contain_callee_marker(
    tcx: TyCtxt,
    body: &MutableBody,
    bbs: &[BasicBlockIdx],
    marker_sym: Symbol,
) -> bool {
    bbs.iter().any(|&bb| {
        let TerminatorKind::Call { func, .. } = &body.blocks()[bb].terminator.kind else {
            return false;
        };
        let Ok(fn_ty) = func.ty(body.locals()) else {
            return false;
        };
        let TyKind::RigidTy(RigidTy::FnDef(def, _)) = fn_ty.kind() else {
            return false;
        };
        KaniAttributes::for_def_id(tcx, def.def_id()).fn_marker() == Some(marker_sym)
    })
}

impl LoopContractPass {
    /// Detects call-site `kani_register_callee_loop_contract` markers (`kani#4893`), inlines the
    /// combinator wrapper chain until the callee's natural loop is exposed inside this body, and
    /// attaches the invariant closure (and optional `loop_modifies` clause) to that loop's latch.
    fn transform_callee_loop_contracts(&mut self, tcx: TyCtxt, body: &mut MutableBody) -> bool {
        const MAX_INLINE_DEPTH: usize = 10;
        let marker_sym = Symbol::intern("kani_register_callee_loop_contract");
        let boundary_sym = Symbol::intern("kani_callee_loop_call_boundary");

        // Collect all marker and call-boundary blocks up front.
        let mut markers = Vec::new();
        let mut boundary_calls: HashMap<String, (BasicBlockIdx, BasicBlockIdx)> = HashMap::new();
        for (bb_idx, block) in body.blocks().iter().enumerate() {
            let TerminatorKind::Call { func, args, destination, target: Some(after_bb), .. } =
                &block.terminator.kind
            else {
                continue;
            };
            let Ok(fn_ty) = func.ty(body.locals()) else {
                continue;
            };
            let TyKind::RigidTy(RigidTy::FnDef(def, _)) = fn_ty.kind() else {
                continue;
            };
            let marker = KaniAttributes::for_def_id(tcx, def.def_id()).fn_marker();
            if marker == Some(marker_sym) && args.len() == 2 {
                let full_name = def.name();
                let Some(loop_id) = full_name
                    .rsplit("::")
                    .next()
                    .and_then(|name| name.strip_prefix("kani_register_callee_loop_contract"))
                else {
                    continue;
                };
                markers.push((
                    bb_idx,
                    args[0].clone(),
                    args[1].clone(),
                    destination.clone(),
                    *after_bb,
                    block.terminator.source_info.span,
                    loop_id.to_string(),
                ));
            } else if marker == Some(boundary_sym)
                && args.len() == 1
                && let full_name = def.name()
                && let Some(loop_id) = full_name
                    .rsplit("::")
                    .next()
                    .and_then(|name| name.strip_prefix("kani_callee_loop_call_boundary"))
                && let Some(outer_bb) = body.blocks().iter().position(|outer| {
                    matches!(
                        &outer.terminator.kind,
                        TerminatorKind::Call { target: Some(target), .. } if *target == bb_idx
                    )
                })
            {
                boundary_calls.insert(loop_id.to_string(), (outer_bb, bb_idx));
            }
        }
        if markers.is_empty() {
            return false;
        }

        let mut changed = false;
        for (reg_bb, inv_ref_arg, modifies_arg, reg_dest, after_bb, reg_span, loop_id) in markers {
            // Locate the invariant closure local from `inv_ref_arg` (`&__kani_callee_loop_inv...`).
            let Some(inv_ref_local) = (match &inv_ref_arg {
                Operand::Copy(p) | Operand::Move(p) if p.projection.is_empty() => Some(p.local),
                _ => None,
            }) else {
                continue;
            };
            let inv_local = body.blocks()[reg_bb]
                .statements
                .iter()
                .rev()
                .find_map(|stmt| match &stmt.kind {
                    StatementKind::Assign(lhs, Rvalue::Ref(_, _, rhs))
                        if lhs.local == inv_ref_local && rhs.projection.is_empty() =>
                    {
                        Some(rhs.local)
                    }
                    _ => None,
                })
                .unwrap_or(inv_ref_local);

            // Extract optional `modifies_local` from `modifies_arg` (`&kani_callee_loop_modifies` or `&()`).
            let modifies_ref_local = match &modifies_arg {
                Operand::Copy(p) | Operand::Move(p) if p.projection.is_empty() => Some(p.local),
                _ => None,
            };
            let modifies_local = modifies_ref_local.and_then(|mref| {
                let inner = body.blocks()[reg_bb]
                    .statements
                    .iter()
                    .rev()
                    .find_map(|stmt| match &stmt.kind {
                        StatementKind::Assign(lhs, Rvalue::Ref(_, _, rhs))
                            if lhs.local == mref && rhs.projection.is_empty() =>
                        {
                            Some(rhs.local)
                        }
                        _ => None,
                    })
                    .unwrap_or(mref);
                let is_explicit_binding = body.var_debug_info().iter().any(|info| {
                    info.name == "kani_callee_loop_modifies"
                        && matches!(
                            &info.value,
                            VarDebugInfoContents::Place(p)
                                if p.local == inner && p.projection.is_empty()
                        )
                });
                if is_explicit_binding {
                    Some(inner)
                } else {
                    let ty = body.locals()[inner].ty;
                    let peeled_ty = match ty.kind() {
                        TyKind::RigidTy(RigidTy::Ref(_, pointee, _)) => pointee,
                        _ => ty,
                    };
                    let is_unit = matches!(
                        peeled_ty.kind(),
                        TyKind::RigidTy(RigidTy::Tuple(ts)) if ts.is_empty()
                    );
                    if is_unit { None } else { Some(inner) }
                }
            });

            // Keep `inv_local`, `inv_ref_local`, and `modifies_local` alive across the inlined loop.
            let mut keep_alive = HashSet::new();
            keep_alive.insert(inv_local);
            keep_alive.insert(inv_ref_local);
            if let Some(m) = modifies_ref_local {
                keep_alive.insert(m);
            }
            if let Some(m) = modifies_local {
                keep_alive.insert(m);
            }
            for bb_i in 0..body.blocks().len() {
                let stmts = &body.blocks()[bb_i].statements;
                if stmts.iter().any(
                    |s| matches!(s.kind, StatementKind::StorageDead(l) if keep_alive.contains(&l)),
                ) {
                    let filtered: Vec<_> = stmts
                        .iter()
                        .filter(|s| {
                            !matches!(s.kind, StatementKind::StorageDead(l) if keep_alive.contains(&l))
                        })
                        .cloned()
                        .collect();
                    body.replace_statements(&SourceInstruction::Terminator { bb: bb_i }, filtered);
                }
            }

            // Replace the marker call with `_dest = true; goto after_bb;`.
            body.assign_to(
                reg_dest,
                Rvalue::Use(
                    Operand::Constant(ConstOperand {
                        span: reg_span,
                        user_ty: None,
                        const_: MirConst::from_bool(true),
                    }),
                    WithRetag::No,
                ),
                &mut SourceInstruction::Terminator { bb: reg_bb },
                InsertPosition::Before,
            );
            body.replace_terminator(
                &SourceInstruction::Terminator { bb: reg_bb },
                Terminator {
                    kind: TerminatorKind::Goto { target: after_bb },
                    source_info: synthetic_source_info(reg_span),
                },
            );

            // The macro wraps the annotated call in an identity boundary function whose name
            // carries this marker's loop id. Its argument temp is the destination of the
            // annotated outer call, so argument computations with loops cannot be mistaken for
            // the annotated call.
            let Some(&(first_call_bb, boundary_bb)) = boundary_calls.get(&loop_id) else {
                tcx.dcx().span_err(
                    rustc_internal::internal(tcx, reg_span),
                    "call-site `#[kani::loop_invariant]` could not find the annotated call",
                );
                continue;
            };
            let boundary_term = body.blocks()[boundary_bb].terminator.clone();
            if let TerminatorKind::Call { args, destination, target: Some(target), .. } =
                boundary_term.kind
                && let Some(arg) = args.into_iter().next()
            {
                body.assign_to(
                    destination,
                    Rvalue::Use(arg, WithRetag::No),
                    &mut SourceInstruction::Terminator { bb: boundary_bb },
                    InsertPosition::Before,
                );
                body.replace_terminator(
                    &SourceInstruction::Terminator { bb: boundary_bb },
                    Terminator {
                        kind: TerminatorKind::Goto { target },
                        source_info: boundary_term.source_info,
                    },
                );
            }

            if call_uses_transformed_callee(tcx, body, &self.stubs, first_call_bb) {
                tcx.dcx().span_err(
                    rustc_internal::internal(tcx, reg_span),
                    "call-site `#[kani::loop_invariant]` does not support callees with function \
                     contracts or stubs",
                );
                continue;
            }

            // Iteratively inline the loop-reaching call chain until a natural loop is exposed.
            let mut inlined_bbs: HashSet<BasicBlockIdx> = HashSet::new();
            let mut inlined_locals: Vec<Local> = Vec::new();
            let mut call_to_inline = Some(first_call_bb);
            let mut found_loop: Option<NaturalLoop> = None;
            let mut unsupported_callee = false;

            for step in 0..MAX_INLINE_DEPTH {
                let Some(cbb) = call_to_inline else { break };
                if call_uses_transformed_callee(tcx, body, &self.stubs, cbb) {
                    tcx.dcx().span_err(
                        rustc_internal::internal(tcx, reg_span),
                        "call-site `#[kani::loop_invariant]` does not support callees with \
                         function contracts or stubs",
                    );
                    unsupported_callee = true;
                    break;
                }
                let Some((new_bbs, new_locals)) = inline_call_in_body(tcx, body, cbb, &self.stubs)
                else {
                    break;
                };
                if body_blocks_contain_callee_marker(tcx, body, &new_bbs, marker_sym) {
                    tcx.dcx().span_err(
                        rustc_internal::internal(tcx, reg_span),
                        "nested call-site `#[kani::loop_invariant]` inside an annotated callee \
                         is not supported",
                    );
                    unsupported_callee = true;
                    break;
                }
                inlined_bbs.extend(new_bbs.iter().copied());
                inlined_locals.extend(new_locals.iter().copied());

                // Check if a natural loop now exists inside `inlined_bbs`.
                let loops: Vec<NaturalLoop> = find_natural_loops(body.blocks())
                    .into_iter()
                    .filter(|(head, _, _)| inlined_bbs.contains(head))
                    .collect();
                if let Some(nat_loop) = loops.into_iter().next() {
                    found_loop = Some(nat_loop);
                    break;
                }

                // Otherwise find the call inside the newly inlined blocks that reaches a loop.
                let rem = MAX_INLINE_DEPTH.saturating_sub(step + 1);
                call_to_inline = new_bbs.into_iter().find(|&bb| {
                    if let TerminatorKind::Call { func, .. } = &body.blocks()[bb].terminator.kind
                        && let Ok(fn_ty) = func.ty(body.locals())
                        && let TyKind::RigidTy(RigidTy::FnDef(def, args)) = fn_ty.kind()
                        && let Ok(inst) = Instance::resolve(def, &args)
                    {
                        callee_reaches_loop(tcx, inst, rem, &mut HashSet::new())
                    } else {
                        false
                    }
                });
            }

            if unsupported_callee {
                continue;
            }
            let Some((loop_head, mut loop_blocks, mut latches)) = found_loop else {
                tcx.dcx().span_err(
                    rustc_internal::internal(tcx, reg_span),
                    "call-site `#[kani::loop_invariant]` could not expose a loop after inlining \
                     the callee",
                );
                continue;
            };

            // For any immutable-upvar closure local `f` (e.g. `for_each`'s `call(f)` wrapper or a
            // user closure capturing `&mut acc`), rewrite `r = &mut f` inside `loop_blocks` into
            // `f_tmp = Copy(f); r = &mut f_tmp;` so `f` is never mutably borrowed inside the loop
            // and CBMC never havocs its captured reference fields to NULL.
            let immut_closures: HashSet<Local> = inlined_locals
                .iter()
                .copied()
                .filter(|&l| closure_captures_are_immutable(tcx, body.locals()[l].ty, 0))
                .collect();
            let mut synthetic_closure_copies: HashSet<Local> = HashSet::new();
            if !immut_closures.is_empty() {
                // Only rewrite borrows that are immediately passed as the closure receiver of an
                // invocation (`&mut f` for `FnMut::call_mut`). Other mutable borrows, such as
                // `&mut f` passed to `mem::swap`, must keep referring to the original closure.
                let mut closure_call_args: HashSet<Local> = HashSet::new();
                for &bb in &loop_blocks {
                    if let TerminatorKind::Call { func, args, .. } =
                        &body.blocks()[bb].terminator.kind
                        && let Ok(fn_ty) = func.ty(body.locals())
                        && let TyKind::RigidTy(RigidTy::FnDef(def, fn_args)) = fn_ty.kind()
                        && let Ok(inst) = Instance::resolve(def, &fn_args)
                        && tcx.is_closure_like(rustc_internal::internal(tcx, inst.def.def_id()))
                        && args.len() == 2
                        && let Some(Operand::Copy(p) | Operand::Move(p)) = args.first()
                        && p.projection.is_empty()
                    {
                        closure_call_args.insert(p.local);
                    }
                }
                let mut loop_assign_count: HashMap<Local, usize> = HashMap::new();
                for &bb in &loop_blocks {
                    for stmt in &body.blocks()[bb].statements {
                        if let StatementKind::Assign(lhs, _) = &stmt.kind {
                            *loop_assign_count.entry(lhs.local).or_insert(0) += 1;
                        }
                    }
                }
                for &bb in &loop_blocks {
                    let orig_stmts = body.blocks()[bb].statements.clone();
                    let mut rewritten = Vec::with_capacity(orig_stmts.len());
                    let mut did_rewrite = false;
                    for stmt in orig_stmts {
                        if let StatementKind::Assign(
                            ref lhs,
                            Rvalue::Ref(ref rgn, bk @ BorrowKind::Mut { .. }, ref rhs),
                        ) = stmt.kind
                            && lhs.projection.is_empty()
                            && closure_call_args.contains(&lhs.local)
                            && loop_assign_count.get(&lhs.local).copied().unwrap_or(0) == 1
                            && rhs.projection.is_empty()
                            && immut_closures.contains(&rhs.local)
                        {
                            let f_local = rhs.local;
                            let f_ty = body.locals()[f_local].ty;
                            let span = stmt.source_info.span;
                            let tmp = body.new_local(f_ty, span, Mutability::Mut);
                            synthetic_closure_copies.insert(tmp);
                            rewritten.push(Statement {
                                kind: StatementKind::StorageLive(tmp),
                                source_info: synthetic_source_info(span),
                            });
                            rewritten.push(Statement {
                                kind: StatementKind::Assign(
                                    Place::from(tmp),
                                    Rvalue::Use(Operand::Copy(Place::from(f_local)), WithRetag::No),
                                ),
                                source_info: synthetic_source_info(span),
                            });
                            rewritten.push(Statement {
                                kind: StatementKind::Assign(
                                    lhs.clone(),
                                    Rvalue::Ref(rgn.clone(), bk, Place::from(tmp)),
                                ),
                                source_info: stmt.source_info,
                            });
                            did_rewrite = true;
                        } else {
                            rewritten.push(stmt);
                        }
                    }
                    if did_rewrite {
                        body.replace_statements(&SourceInstruction::Terminator { bb }, rewritten);
                    }
                }
            }

            // Inline loop-free closure calls inside `loop_blocks` (up to depth 2, e.g.
            // `Iterator::for_each`'s `call` adapter + the user closure) so writes through captured
            // `&mut` references appear directly in the loop body for CBMC's assigns inference and
            // frame-condition checks.
            for _ in 0..2 {
                let closure_call_bbs: Vec<BasicBlockIdx> = loop_blocks
                    .iter()
                    .copied()
                    .filter(|&bb| {
                        let TerminatorKind::Call { func, args, .. } =
                            &body.blocks()[bb].terminator.kind
                        else {
                            return false;
                        };
                        let Ok(fn_ty) = func.ty(body.locals()) else {
                            return false;
                        };
                        let TyKind::RigidTy(RigidTy::FnDef(def, fn_args)) = fn_ty.kind() else {
                            return false;
                        };
                        let Ok(inst) = Instance::resolve(def, &fn_args) else {
                            return false;
                        };
                        if !tcx.is_closure_like(rustc_internal::internal(tcx, inst.def.def_id()))
                            || args.len() != 2
                        {
                            return false;
                        }
                        let Some(cbody) = instance_body(tcx, inst) else {
                            return false;
                        };
                        cbody.spread_arg().is_none() && find_natural_loops(&cbody.blocks).is_empty()
                    })
                    .collect();
                if closure_call_bbs.is_empty() {
                    break;
                }
                let mut did_inline_closure = false;
                for cbb in closure_call_bbs {
                    if let Some((new_bbs, new_locals)) =
                        inline_call_in_body(tcx, body, cbb, &self.stubs)
                    {
                        if body_blocks_contain_callee_marker(tcx, body, &new_bbs, marker_sym) {
                            tcx.dcx().span_err(
                                rustc_internal::internal(tcx, reg_span),
                                "nested call-site `#[kani::loop_invariant]` inside an annotated \
                                 callee is not supported",
                            );
                        }
                        inlined_bbs.extend(new_bbs.iter().copied());
                        inlined_locals.extend(new_locals.iter().copied());
                        did_inline_closure = true;
                    }
                }
                if !did_inline_closure {
                    break;
                }
                if let Some((_, updated_blocks, updated_latches)) =
                    find_natural_loops(body.blocks()).into_iter().find(|(h, _, _)| *h == loop_head)
                {
                    loop_blocks = updated_blocks;
                    latches = updated_latches;
                }
            }

            // Propagate immutable closure capture references (`(*self_closure).field`) inside
            // `loop_blocks` back to their pre-loop referent/local (e.g. `&mut acc` or `self`) so
            // CBMC's loop assigns inference does not lose alias information through nested closure
            // structs like `Iterator::for_each`'s `call(f)` adapter.
            if !immut_closures.is_empty() {
                // First inline any pre-loop adapter factory call (e.g. `Iterator::for_each::call`
                // or `Iterator::try_for_each::check`) that constructs an immutable-upvar closure,
                // exposing its `Rvalue::Aggregate` so capture propagation can trace through it.
                let factory_call_bbs: Vec<BasicBlockIdx> = inlined_bbs
                    .iter()
                    .copied()
                    .filter(|bb| !loop_blocks.contains(bb))
                    .filter(|&bb| {
                        let TerminatorKind::Call { func, destination, .. } =
                            &body.blocks()[bb].terminator.kind
                        else {
                            return false;
                        };
                        if !destination.projection.is_empty()
                            || !immut_closures.contains(&destination.local)
                        {
                            return false;
                        }
                        let Ok(fn_ty) = func.ty(body.locals()) else {
                            return false;
                        };
                        let TyKind::RigidTy(RigidTy::FnDef(def, fn_args)) = fn_ty.kind() else {
                            return false;
                        };
                        let Ok(inst) = Instance::resolve(def, &fn_args) else {
                            return false;
                        };
                        let Some(cbody) = instance_body(tcx, inst) else {
                            return false;
                        };
                        cbody.spread_arg().is_none() && find_natural_loops(&cbody.blocks).is_empty()
                    })
                    .collect();
                for fbb in factory_call_bbs {
                    if let Some((new_bbs, new_locals)) =
                        inline_call_in_body(tcx, body, fbb, &self.stubs)
                    {
                        inlined_bbs.extend(new_bbs.iter().copied());
                        inlined_locals.extend(new_locals.iter().copied());
                    }
                }

                let mut assign_count: HashMap<Local, usize> = HashMap::new();
                let mut mutably_aliased: HashSet<Local> = HashSet::new();
                let mut aggr_fields: HashMap<(Local, usize), Local> = HashMap::new();
                let mut copy_alias: HashMap<Local, Local> = HashMap::new();
                let mut ref_place_alias: HashMap<Local, Place> = HashMap::new();
                for block in body.blocks() {
                    for stmt in &block.statements {
                        if let StatementKind::Assign(lhs, rv) = &stmt.kind {
                            if let Rvalue::Ref(_, BorrowKind::Mut { .. }, rhs)
                            | Rvalue::Reborrow(_, Mutability::Mut, rhs)
                            | Rvalue::AddressOf(RawPtrKind::Mut, rhs) = rv
                                && !rhs
                                    .projection
                                    .iter()
                                    .any(|p| matches!(p, ProjectionElem::Deref))
                                && !(rhs.projection.is_empty()
                                    && synthetic_closure_copies.contains(&rhs.local))
                            {
                                // Only direct mutable borrows of `rhs.local` (or its fields, without
                                // dereferencing through it) can mutate `rhs.local` itself (e.g.
                                // `mem::swap(&mut f, &mut g)`). Skip our own synthetic per-call
                                // closure copy locals, which are only borrowed for the inlined
                                // `FnMut::call_mut` receiver.
                                mutably_aliased.insert(rhs.local);
                            }
                            if !lhs.projection.is_empty() {
                                if !lhs
                                    .projection
                                    .iter()
                                    .any(|p| matches!(p, ProjectionElem::Deref))
                                {
                                    mutably_aliased.insert(lhs.local);
                                }
                                continue;
                            }
                            *assign_count.entry(lhs.local).or_insert(0) += 1;
                            match rv {
                                Rvalue::Aggregate(_, ops) => {
                                    for (i, op) in ops.iter().enumerate() {
                                        if let Operand::Copy(p) | Operand::Move(p) = op
                                            && p.projection.is_empty()
                                        {
                                            aggr_fields.insert((lhs.local, i), p.local);
                                        }
                                    }
                                }
                                Rvalue::Use(Operand::Copy(rhs) | Operand::Move(rhs), _)
                                | Rvalue::CopyForDeref(rhs)
                                    if rhs.projection.is_empty() =>
                                {
                                    copy_alias.insert(lhs.local, rhs.local);
                                }
                                Rvalue::Ref(_, _, rhs)
                                | Rvalue::Reborrow(_, _, rhs)
                                | Rvalue::AddressOf(_, rhs) => {
                                    ref_place_alias.insert(lhs.local, rhs.clone());
                                }
                                _ => {}
                            }
                        }
                    }
                    if let TerminatorKind::Call { destination, .. } = &block.terminator.kind {
                        *assign_count.entry(destination.local).or_insert(0) += 1;
                        if !destination.projection.is_empty() {
                            mutably_aliased.insert(destination.local);
                        }
                    }
                }
                // Resolve a place `p` (with Deref / Field projections) through single-assignment
                // copies, references, and immutable-closure aggregates to a pre-loop local.
                let resolve_capture_place = |p: &Place| -> Option<Local> {
                    if p.projection.is_empty() {
                        return None;
                    }
                    let mut cur_local = p.local;
                    let mut proj_queue: VecDeque<ProjectionElem> =
                        p.projection.iter().cloned().collect();
                    let mut saw_closure_field = false;
                    for _ in 0..32 {
                        // First peel any simple copy aliases on `cur_local`.
                        while assign_count.get(&cur_local).copied().unwrap_or(0) <= 1
                            && !mutably_aliased.contains(&cur_local)
                        {
                            if let Some(&next_l) = copy_alias.get(&cur_local) {
                                cur_local = next_l;
                            } else {
                                break;
                            }
                        }
                        let Some(elem) = proj_queue.pop_front() else {
                            return if saw_closure_field && !mutably_aliased.contains(&cur_local) {
                                Some(cur_local)
                            } else {
                                None
                            };
                        };
                        match elem {
                            ProjectionElem::Deref => {
                                if assign_count.get(&cur_local).copied().unwrap_or(0) <= 1
                                    && !mutably_aliased.contains(&cur_local)
                                    && let Some(target_place) = ref_place_alias.get(&cur_local)
                                {
                                    cur_local = target_place.local;
                                    for pe in target_place.projection.iter().rev() {
                                        proj_queue.push_front(pe.clone());
                                    }
                                } else {
                                    return None;
                                }
                            }
                            ProjectionElem::Field(idx, _) => {
                                let is_immut_clo = immut_closures.contains(&cur_local)
                                    || closure_captures_are_immutable(
                                        tcx,
                                        body.locals()[cur_local].ty,
                                        0,
                                    );
                                if is_immut_clo
                                    && assign_count.get(&cur_local).copied().unwrap_or(0) <= 1
                                    && !mutably_aliased.contains(&cur_local)
                                    && let Some(&field_l) = aggr_fields.get(&(cur_local, idx))
                                {
                                    cur_local = field_l;
                                    saw_closure_field = true;
                                } else {
                                    return None;
                                }
                            }
                            _ => return None,
                        }
                    }
                    None
                };

                let mut extra_keep_alive: HashSet<Local> = HashSet::new();
                let mut rewritten_ref_targets: HashMap<Local, Place> = HashMap::new();
                let mut pending_edits: Vec<(BasicBlockIdx, Vec<Statement>)> = Vec::new();
                let region_cap = Region { kind: RegionKind::ReErased };
                for &bb in &loop_blocks {
                    let orig_stmts = body.blocks()[bb].statements.clone();
                    let mut new_stmts = Vec::with_capacity(orig_stmts.len());
                    let mut did_edit = false;
                    for mut stmt in orig_stmts {
                        if let StatementKind::Assign(lhs, rv) = &mut stmt.kind {
                            let rhs_place = match rv {
                                Rvalue::Use(Operand::Copy(p) | Operand::Move(p), _)
                                | Rvalue::CopyForDeref(p) => Some(p.clone()),
                                _ => None,
                            };
                            if let Some(rp) = rhs_place
                                && let Some(orig_l) = resolve_capture_place(&rp)
                            {
                                let lhs_ty = lhs.ty(body.locals()).ok();
                                if assign_count.get(&orig_l).copied().unwrap_or(0) <= 1
                                    && let Some(root_p) = ref_place_alias.get(&orig_l)
                                    && let Some(TyKind::RigidTy(RigidTy::Ref(_, _, mutbl))) =
                                        lhs_ty.map(|t| t.kind())
                                {
                                    let bk = match mutbl {
                                        Mutability::Mut => BorrowKind::Mut {
                                            kind: rustc_public::mir::MutBorrowKind::Default,
                                        },
                                        Mutability::Not => BorrowKind::Shared,
                                    };
                                    *rv = Rvalue::Ref(region_cap.clone(), bk, root_p.clone());
                                    if lhs.projection.is_empty()
                                        && assign_count.get(&lhs.local).copied().unwrap_or(0) <= 1
                                    {
                                        rewritten_ref_targets.insert(lhs.local, root_p.clone());
                                    }
                                    did_edit = true;
                                } else if assign_count.get(&orig_l).copied().unwrap_or(0) <= 1
                                    && lhs_ty == Some(body.locals()[orig_l].ty)
                                {
                                    *rv = Rvalue::Use(
                                        Operand::Copy(Place::from(orig_l)),
                                        WithRetag::No,
                                    );
                                    extra_keep_alive.insert(orig_l);
                                    did_edit = true;
                                }
                            }
                        }
                        new_stmts.push(stmt);
                    }
                    if did_edit {
                        pending_edits.push((bb, new_stmts));
                    }
                }
                for (bb, new_stmts) in pending_edits {
                    body.replace_statements(&SourceInstruction::Terminator { bb }, new_stmts);
                }
                // Fold direct dereferences of single-assignment rewritten ref locals
                // (`tmp = &mut acc; *tmp = val;` -> `acc = val;`) inside `loop_blocks` so CBMC's
                // loop assigns inference directly sees the target local `acc`.
                if !rewritten_ref_targets.is_empty() {
                    let fold_place = |p: &mut Place| -> bool {
                        if matches!(p.projection.first(), Some(ProjectionElem::Deref))
                            && let Some(root_p) = rewritten_ref_targets.get(&p.local)
                        {
                            let mut new_proj = root_p.projection.clone();
                            new_proj.extend_from_slice(&p.projection[1..]);
                            p.local = root_p.local;
                            p.projection = new_proj;
                            true
                        } else {
                            false
                        }
                    };
                    let mut fold_edits: Vec<(BasicBlockIdx, Vec<Statement>)> = Vec::new();
                    for &bb in &loop_blocks {
                        let mut stmts = body.blocks()[bb].statements.clone();
                        let mut did_fold = false;
                        for stmt in &mut stmts {
                            if let StatementKind::Assign(lhs, rv) = &mut stmt.kind {
                                did_fold |= fold_place(lhs);
                                match rv {
                                    Rvalue::Use(Operand::Copy(p) | Operand::Move(p), _)
                                    | Rvalue::Ref(_, _, p)
                                    | Rvalue::Reborrow(_, _, p)
                                    | Rvalue::AddressOf(_, p)
                                    | Rvalue::CopyForDeref(p)
                                    | Rvalue::Discriminant(p)
                                    | Rvalue::Len(p) => {
                                        did_fold |= fold_place(p);
                                    }
                                    Rvalue::BinaryOp(_, a, b)
                                    | Rvalue::CheckedBinaryOp(_, a, b) => {
                                        if let Operand::Copy(p) | Operand::Move(p) = a {
                                            did_fold |= fold_place(p);
                                        }
                                        if let Operand::Copy(p) | Operand::Move(p) = b {
                                            did_fold |= fold_place(p);
                                        }
                                    }
                                    Rvalue::UnaryOp(_, a) | Rvalue::Cast(_, a, _) => {
                                        if let Operand::Copy(p) | Operand::Move(p) = a {
                                            did_fold |= fold_place(p);
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        if did_fold {
                            fold_edits.push((bb, stmts));
                        }
                    }
                    for (bb, stmts) in fold_edits {
                        body.replace_statements(&SourceInstruction::Terminator { bb }, stmts);
                    }
                }
                if !extra_keep_alive.is_empty() {
                    for bb_i in 0..body.blocks().len() {
                        let stmts = &body.blocks()[bb_i].statements;
                        if stmts.iter().any(|s| {
                            matches!(s.kind, StatementKind::StorageDead(l) if extra_keep_alive.contains(&l))
                        }) {
                            let filtered: Vec<_> = stmts
                                .iter()
                                .filter(|s| {
                                    !matches!(s.kind, StatementKind::StorageDead(l) if extra_keep_alive.contains(&l))
                                })
                                .cloned()
                                .collect();
                            body.replace_statements(
                                &SourceInstruction::Terminator { bb: bb_i },
                                filtered,
                            );
                        }
                    }
                }
            }

            // Inspect the invariant closure's parameter types (arity 0, 1, or 2).
            let inv_ty = body.locals()[inv_local].ty;
            let internal_inv_ty = rustc_internal::internal(tcx, inv_ty);
            let rustc_middle::ty::TyKind::Closure(_, closure_args) = internal_inv_ty.kind() else {
                continue;
            };
            let sig = closure_args.as_closure().sig().skip_binder();
            let rustc_middle::ty::TyKind::Tuple(param_tuple) = sig.inputs()[0].kind() else {
                continue;
            };
            let param_tys: Vec<Ty> = param_tuple.iter().map(rustc_internal::stable).collect();

            // Helper: map any `&mut T` / `*mut T` local initialized outside the loop via
            // `p = &mut orig` (or `p = Copy/Move(q)`) back to its root local `orig`, so mutating
            // through `&mut self` inside `try_fold` / `extend_desugared` also tracks caller-side
            // temporaries like `(0..n)` in `(0..n).try_for_each(...)` or `vector` in
            // `SpecFromIterNested::from_iter`.
            let inlined_set: HashSet<Local> = inlined_locals.iter().copied().collect();
            let mut ref_origin: HashMap<Local, Local> = HashMap::new();
            for (bb, block) in body.blocks().iter().enumerate() {
                if loop_blocks.contains(&bb) {
                    continue;
                }
                for stmt in &block.statements {
                    if let StatementKind::Assign(lhs, rv) = &stmt.kind
                        && lhs.projection.is_empty()
                        && matches!(
                            body.locals()[lhs.local].ty.kind(),
                            TyKind::RigidTy(
                                RigidTy::Ref(_, _, Mutability::Mut)
                                    | RigidTy::RawPtr(_, Mutability::Mut)
                            )
                        )
                    {
                        match rv {
                            Rvalue::Ref(_, BorrowKind::Mut { .. }, rhs)
                            | Rvalue::Reborrow(_, Mutability::Mut, rhs)
                            | Rvalue::AddressOf(RawPtrKind::Mut, rhs)
                            | Rvalue::Use(Operand::Copy(rhs) | Operand::Move(rhs), _)
                                if rhs.projection.is_empty() =>
                            {
                                ref_origin.entry(lhs.local).or_insert(rhs.local);
                            }
                            _ => {}
                        }
                    }
                }
            }
            let resolve_origin = |mut l: Local| -> Local {
                let mut seen = HashSet::new();
                while seen.insert(l) {
                    if let Some(&orig) = ref_origin.get(&l) {
                        l = orig;
                    } else {
                        break;
                    }
                }
                l
            };

            // Helper: collect locals written or mutably borrowed inside `loop_blocks` (including
            // locals passed as `&mut T` arguments to calls inside `loop_blocks`).
            let mut loop_written_locals: HashSet<Local> = HashSet::new();
            for &bb in &loop_blocks {
                let block = &body.blocks()[bb];
                for stmt in &block.statements {
                    if let StatementKind::Assign(lhs, rv) = &stmt.kind {
                        loop_written_locals.insert(lhs.local);
                        if lhs.projection.iter().any(|e| matches!(e, ProjectionElem::Deref)) {
                            loop_written_locals.insert(resolve_origin(lhs.local));
                        }
                        if let Rvalue::Ref(_, BorrowKind::Mut { .. }, rhs)
                        | Rvalue::Reborrow(_, Mutability::Mut, rhs)
                        | Rvalue::AddressOf(RawPtrKind::Mut, rhs) = rv
                        {
                            loop_written_locals.insert(rhs.local);
                            loop_written_locals.insert(resolve_origin(rhs.local));
                        }
                    }
                }
                if let TerminatorKind::Call { args, destination, .. } = &block.terminator.kind {
                    loop_written_locals.insert(destination.local);
                    for arg in args {
                        if let Operand::Copy(p) | Operand::Move(p) = arg
                            && p.projection.is_empty()
                            && matches!(
                                body.locals()[p.local].ty.kind(),
                                TyKind::RigidTy(RigidTy::Ref(_, _, Mutability::Mut))
                            )
                        {
                            loop_written_locals.insert(resolve_origin(p.local));
                        }
                    }
                }
            }

            // Identify the iterator local passed to `Iterator::next(&mut iter)` in `loop_blocks`.
            let iter_trait = tcx.get_diagnostic_item(sym::Iterator);
            let mut iter_local: Option<Local> = None;
            for &bb in &loop_blocks {
                let block = &body.blocks()[bb];
                if let TerminatorKind::Call { func, args, .. } = &block.terminator.kind
                    && let Ok(fn_ty) = func.ty(body.locals())
                    && let TyKind::RigidTy(RigidTy::FnDef(def, _)) = fn_ty.kind()
                    && let def_id = rustc_internal::internal(tcx, def.def_id())
                    && tcx.item_name(def_id).as_str() == "next"
                    && (iter_trait.is_none() || tcx.trait_of_assoc(def_id) == iter_trait)
                    && let Some(Operand::Copy(arg_p) | Operand::Move(arg_p)) = args.first()
                    && arg_p.projection.is_empty()
                {
                    let ref_l = arg_p.local;
                    let base = block
                        .statements
                        .iter()
                        .rev()
                        .find_map(|s| match &s.kind {
                            StatementKind::Assign(lhs, Rvalue::Ref(_, _, rhs))
                                if lhs.local == ref_l && rhs.projection.is_empty() =>
                            {
                                Some(rhs.local)
                            }
                            _ => None,
                        })
                        .unwrap_or(ref_l);
                    iter_local = Some(base);
                    break;
                }
            }

            // Helper to match an inlined local against an expected `&T` closure parameter type.
            let find_local_matching_ref_ty = |ref_ty: Ty,
                                              exclude: Option<Local>,
                                              body: &MutableBody|
             -> Option<(Local, Ty, bool)> {
                let TyKind::RigidTy(RigidTy::Ref(_, pointee, _)) = ref_ty.kind() else {
                    return None;
                };
                // Prefer an inlined local written/borrowed in the loop and defined before the loop.
                let inlined_set: HashSet<Local> = inlined_locals.iter().copied().collect();
                let mut candidates = Vec::new();
                for &l in &inlined_locals {
                    if Some(l) == exclude {
                        continue;
                    }
                    let lty = body.locals()[l].ty;
                    if lty == pointee {
                        candidates.push((l, false));
                    } else if let TyKind::RigidTy(RigidTy::Ref(_, inner, Mutability::Mut)) =
                        lty.kind()
                        && inner == pointee
                    {
                        candidates.push((l, true));
                    }
                }
                // Prefer a candidate that is written in the loop and used/defined outside the loop body.
                let defined_before_loop: HashSet<Local> = body
                    .blocks()
                    .iter()
                    .enumerate()
                    .filter(|(bb, _)| !loop_blocks.contains(bb))
                    .flat_map(|(_, b)| {
                        b.statements.iter().filter_map(|s| match &s.kind {
                            StatementKind::Assign(p, _) if inlined_set.contains(&p.local) => {
                                Some(p.local)
                            }
                            _ => None,
                        })
                    })
                    .collect();
                candidates
                    .iter()
                    .copied()
                    .find(|(l, _)| {
                        defined_before_loop.contains(l) && loop_written_locals.contains(l)
                    })
                    .or_else(|| {
                        candidates.iter().copied().find(|(l, _)| defined_before_loop.contains(l))
                    })
                    .or_else(|| candidates.first().copied())
                    .map(|(l, is_mut_ref)| (l, pointee, is_mut_ref))
            };

            // Order `SwitchInt` branches inside `loop_blocks` so exit targets precede in-loop
            // targets. Because codegen emits blocks in reverse postorder (`postorder(...).rev()`),
            // visiting exit branches first in postorder places all loop blocks contiguously before
            // the exit/return blocks (and their `DEAD` instructions) in the emitted GOTO program.
            let mut switch_edits: Vec<(BasicBlockIdx, Terminator)> = Vec::new();
            for &bb in &loop_blocks {
                if let TerminatorKind::SwitchInt { discr, targets } =
                    &body.blocks()[bb].terminator.kind
                {
                    let orig_branches: Vec<_> = targets.branches().collect();
                    let mut sorted_branches = orig_branches.clone();
                    sorted_branches.sort_by_key(|&(_, target)| loop_blocks.contains(&target));
                    if sorted_branches != orig_branches {
                        let mut term = body.blocks()[bb].terminator.clone();
                        term.kind = TerminatorKind::SwitchInt {
                            discr: discr.clone(),
                            targets: SwitchTargets::new(sorted_branches, targets.otherwise()),
                        };
                        switch_edits.push((bb, term));
                    }
                }
            }
            for (bb, term) in switch_edits {
                body.replace_terminator(&SourceInstruction::Terminator { bb }, term);
            }

            // Build `preheader_bb` (executed once on loop entry, before `loop_head`) to compute
            // `&inv_local`, optional `&acc_local`, and optional `&iter_local`, and `latch_bb`
            // (empty statements + call to `run_callee_loop_contract_{0,1,2}`) as the loop back-edge.
            let region = Region { kind: RegionKind::ReErased };
            let mut preheader_stmts = Vec::new();
            let make_shared_ref = |body: &mut MutableBody,
                                   stmts: &mut Vec<Statement>,
                                   local: Local,
                                   pointee: Ty,
                                   is_mut_ref: bool|
             -> Operand {
                let ref_ty = Ty::new_ref(region.clone(), pointee, Mutability::Not);
                let ref_local = body.new_local(ref_ty, reg_span, Mutability::Not);
                let target_place = if is_mut_ref {
                    Place { local, projection: vec![ProjectionElem::Deref] }
                } else {
                    Place::from(local)
                };
                stmts.push(Statement {
                    kind: StatementKind::Assign(
                        Place::from(ref_local),
                        Rvalue::Ref(region.clone(), BorrowKind::Shared, target_place),
                    ),
                    source_info: synthetic_source_info(reg_span),
                });
                Operand::Copy(Place::from(ref_local))
            };

            let inv_ref_op = make_shared_ref(body, &mut preheader_stmts, inv_local, inv_ty, false);

            let (register_instance, call_args) = match param_tys.len() {
                0 => {
                    let fn_def = self.run_callee_contract_0.unwrap();
                    let inst =
                        Instance::resolve(fn_def, &GenericArgs(vec![GenericArgKind::Type(inv_ty)]))
                            .unwrap();
                    (inst, vec![inv_ref_op])
                }
                1 => {
                    let Some((acc_l, acc_ty, acc_is_ref)) =
                        find_local_matching_ref_ty(param_tys[0], None, body)
                    else {
                        tcx.dcx().span_err(
                            rustc_internal::internal(tcx, reg_span),
                            "call-site `#[kani::loop_invariant]` could not match its parameter to \
                             a loop state variable in the callee",
                        );
                        continue;
                    };
                    let acc_op =
                        make_shared_ref(body, &mut preheader_stmts, acc_l, acc_ty, acc_is_ref);
                    let fn_def = self.run_callee_contract_1.unwrap();
                    let inst = Instance::resolve(
                        fn_def,
                        &GenericArgs(vec![
                            GenericArgKind::Type(inv_ty),
                            GenericArgKind::Type(acc_ty),
                        ]),
                    )
                    .unwrap();
                    (inst, vec![inv_ref_op, acc_op])
                }
                2 => {
                    let iter_match = iter_local
                        .and_then(|il| {
                            let TyKind::RigidTy(RigidTy::Ref(_, pointee, _)) = param_tys[1].kind()
                            else {
                                return None;
                            };
                            let lty = body.locals()[il].ty;
                            if lty == pointee {
                                Some((il, pointee, false))
                            } else if let TyKind::RigidTy(RigidTy::Ref(_, inner, Mutability::Mut)) =
                                lty.kind()
                                && inner == pointee
                            {
                                Some((il, pointee, true))
                            } else {
                                None
                            }
                        })
                        .or_else(|| find_local_matching_ref_ty(param_tys[1], None, body));
                    let Some((it_l, it_ty, it_is_ref)) = iter_match else {
                        tcx.dcx().span_err(
                            rustc_internal::internal(tcx, reg_span),
                            "call-site `#[kani::loop_invariant]` could not match its second \
                             parameter to the iterator in the callee loop",
                        );
                        continue;
                    };
                    let Some((acc_l, acc_ty, acc_is_ref)) =
                        find_local_matching_ref_ty(param_tys[0], Some(it_l), body)
                    else {
                        tcx.dcx().span_err(
                            rustc_internal::internal(tcx, reg_span),
                            "call-site `#[kani::loop_invariant]` could not match its first \
                             parameter to the accumulator in the callee loop",
                        );
                        continue;
                    };
                    let acc_op =
                        make_shared_ref(body, &mut preheader_stmts, acc_l, acc_ty, acc_is_ref);
                    let it_op = make_shared_ref(body, &mut preheader_stmts, it_l, it_ty, it_is_ref);
                    let fn_def = self.run_callee_contract_2.unwrap();
                    let inst = Instance::resolve(
                        fn_def,
                        &GenericArgs(vec![
                            GenericArgKind::Type(inv_ty),
                            GenericArgKind::Type(acc_ty),
                            GenericArgKind::Type(it_ty),
                        ]),
                    )
                    .unwrap();
                    (inst, vec![inv_ref_op, acc_op, it_op])
                }
                _ => continue,
            };

            let preheader_bb = body.push_raw_bb(BasicBlock {
                statements: preheader_stmts,
                terminator: Terminator {
                    kind: TerminatorKind::Goto { target: loop_head },
                    source_info: synthetic_source_info(reg_span),
                },
            });

            // Redirect every non-loop incoming edge `pred -> loop_head` through `preheader_bb`.
            for bb_i in 0..preheader_bb {
                if loop_blocks.contains(&bb_i) {
                    continue;
                }
                if body.blocks()[bb_i].terminator.successors().contains(&loop_head) {
                    let mut term = body.blocks()[bb_i].terminator.clone();
                    redirect_edge(&mut term, loop_head, preheader_bb);
                    body.replace_terminator(&SourceInstruction::Terminator { bb: bb_i }, term);
                }
            }

            let ret_local = body.new_local(Ty::bool_ty(), reg_span, Mutability::Mut);
            let fn_const = MirConst::try_new_zero_sized(register_instance.ty()).unwrap();
            let latch_bb = body.push_raw_bb(BasicBlock {
                statements: Vec::new(),
                terminator: Terminator {
                    kind: TerminatorKind::Call {
                        func: Operand::Constant(ConstOperand {
                            span: reg_span,
                            user_ty: None,
                            const_: fn_const,
                        }),
                        args: call_args,
                        destination: Place::from(ret_local),
                        target: Some(loop_head),
                        unwind: UnwindAction::Continue,
                    },
                    source_info: synthetic_source_info(reg_span),
                },
            });

            // Redirect every back-edge `latch -> loop_head` to `latch_bb`.
            for latch in latches {
                let mut term = body.blocks()[latch].terminator.clone();
                redirect_edge(&mut term, loop_head, latch_bb);
                body.replace_terminator(&SourceInstruction::Terminator { bb: latch }, term);
            }

            // Wire explicit `loop_modifies` and append modified loop-carried / exit-live inlined
            // locals (and any caller-side receiver/iterator local mutably borrowed by the inlined
            // combinator call, e.g. `(0..n)` in `(0..n).try_for_each(...)`).
            if let Some(m_local) = modifies_local {
                self.loop_modifies_bindings.push((m_local, register_instance));

                let mut used_outside: HashSet<Local> = HashSet::new();
                for (bb, block) in body.blocks().iter().enumerate() {
                    if loop_blocks.contains(&bb) {
                        continue;
                    }
                    for stmt in &block.statements {
                        if let StatementKind::Assign(p, rv) = &stmt.kind {
                            used_outside.insert(p.local);
                            if let Rvalue::Ref(_, _, rhs)
                            | Rvalue::Reborrow(_, _, rhs)
                            | Rvalue::AddressOf(_, rhs)
                            | Rvalue::CopyForDeref(rhs)
                            | Rvalue::Discriminant(rhs)
                            | Rvalue::Len(rhs) = rv
                            {
                                used_outside.insert(rhs.local);
                            }
                            if let Rvalue::Use(Operand::Copy(rhs) | Operand::Move(rhs), _) = rv {
                                used_outside.insert(rhs.local);
                            }
                            if let Rvalue::Aggregate(_, ops) = rv {
                                for op in ops {
                                    if let Operand::Copy(p) | Operand::Move(p) = op {
                                        used_outside.insert(p.local);
                                    }
                                }
                            }
                        }
                    }
                    match &block.terminator.kind {
                        TerminatorKind::Call { args, destination, .. } => {
                            used_outside.insert(destination.local);
                            for arg in args {
                                if let Operand::Copy(p) | Operand::Move(p) = arg {
                                    used_outside.insert(p.local);
                                }
                            }
                        }
                        TerminatorKind::SwitchInt {
                            discr: Operand::Copy(p) | Operand::Move(p),
                            ..
                        }
                        | TerminatorKind::Drop { place: p, .. } => {
                            used_outside.insert(p.local);
                        }
                        _ => {}
                    }
                }
                // Caller-visible variables are part of the user's frame and must be listed in an
                // explicit `loop_modifies` clause; only hidden temporaries and callee-internal
                // state are added automatically.
                let user_named_locals: HashSet<Local> = body
                    .var_debug_info()
                    .iter()
                    .filter_map(|info| match &info.value {
                        VarDebugInfoContents::Place(p) if p.projection.is_empty() => Some(p.local),
                        _ => None,
                    })
                    .collect();
                let mut candidates: Vec<Local> = inlined_locals.clone();
                // Also include hidden root locals of `&mut` references passed into the inlined
                // chain (e.g., the temporary `&mut (0..n)` in `try_for_each`).
                for &l in &inlined_locals {
                    if matches!(
                        body.locals()[l].ty.kind(),
                        TyKind::RigidTy(RigidTy::Ref(_, _, Mutability::Mut))
                    ) {
                        let orig = resolve_origin(l);
                        if !inlined_set.contains(&orig) && !user_named_locals.contains(&orig) {
                            candidates.push(orig);
                        }
                    }
                }
                let mut gen_locals: Vec<Local> = candidates
                    .into_iter()
                    .filter(|l| {
                        !immut_closures.contains(l)
                            && used_outside.contains(l)
                            && loop_written_locals.contains(l)
                            && body.locals()[*l].ty.layout().is_ok_and(|lay| {
                                !lay.shape().is_sized() || lay.shape().size.bytes() > 0
                            })
                    })
                    .collect();
                gen_locals.sort_unstable();
                gen_locals.dedup();
                if !gen_locals.is_empty() {
                    self.generated_loop_modifies.push((register_instance, gen_locals));
                }
            }

            changed = true;
        }
        changed
    }
}
