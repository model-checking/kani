// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
//
//! Call-site `#[kani::loop_invariant]` transformation for callee and combinator loops (`kani#4893`).
//!
//! When a user annotates a call expression (e.g. `iter.for_each(...)` or `iter.collect()`) with
//! `#[kani::loop_invariant(...)]`, the macro wraps the call with a registration marker and an
//! identity boundary call. This module inlines the callee chain until the target natural loop is
//! exposed in the caller body, propagates immutable closure captures so CBMC's loop assigns
//! inference retains alias information, and wires the invariant closure and `loop_modifies`
//! clause onto a dedicated preheader and latch block.

use super::loop_contracts::LoopContractPass;
use super::{TransformPass, instance_body};
use crate::kani_middle::KaniAttributes;
use crate::kani_middle::codegen_units::Stubs;
use crate::kani_middle::transform::body::{
    InsertPosition, MutableBody, SourceInstruction, synthetic_source_info,
};
use crate::kani_middle::transform::stubs::ExternFnStubPass;
use rustc_middle::ty::TyCtxt;
use rustc_public::CrateDef;
use rustc_public::mir::mono::Instance;
use rustc_public::mir::visit::{Location, PlaceContext};
use rustc_public::mir::{
    BasicBlock, BasicBlockIdx, Body, BorrowKind, ConstOperand, CopyNonOverlapping, Local,
    MirVisitor, Mutability, NonDivergingIntrinsic, Operand, Place, ProjectionElem, RawPtrKind,
    Rvalue, Statement, StatementKind, SwitchTargets, Terminator, TerminatorKind, UnwindAction,
    VarDebugInfoContents, WithRetag,
};
use rustc_public::rustc_internal;
use rustc_public::ty::{
    GenericArgKind, GenericArgs, MirConst, Region, RegionKind, RigidTy, Ty, TyKind,
};
use rustc_span::{Symbol, sym};
use std::collections::{HashMap, HashSet, VecDeque};

/// Natural loop `(head, body_blocks, latch_blocks)` computed from CFG dominators.
type NaturalLoop = (BasicBlockIdx, HashSet<BasicBlockIdx>, Vec<BasicBlockIdx>);

/// State of an inlined callee loop while its closure captures and contract hooks are wired.
struct InlinedLoop {
    head: BasicBlockIdx,
    blocks: HashSet<BasicBlockIdx>,
    latches: Vec<BasicBlockIdx>,
    inlined_bbs: HashSet<BasicBlockIdx>,
    inlined_locals: Vec<Local>,
}

struct CalleeMarker {
    reg_bb: BasicBlockIdx,
    inv_ref_arg: Operand,
    modifies_arg: Operand,
    reg_dest: Place,
    after_bb: BasicBlockIdx,
    reg_span: rustc_public::ty::Span,
    loop_id: String,
}

fn is_zst(ty: Ty) -> bool {
    ty.layout().is_ok_and(|l| l.shape().is_sized() && l.shape().size.bytes() == 0)
}

fn is_mut_borrow_rvalue(rv: &Rvalue) -> Option<&Place> {
    match rv {
        Rvalue::Ref(_, BorrowKind::Mut { .. }, p)
        | Rvalue::Reborrow(_, Mutability::Mut, p)
        | Rvalue::AddressOf(RawPtrKind::Mut, p) => Some(p),
        _ => None,
    }
}

fn call_callee_instance(body: &MutableBody, bb: BasicBlockIdx) -> Option<Instance> {
    let TerminatorKind::Call { func, .. } = &body.blocks()[bb].terminator.kind else {
        return None;
    };
    let TyKind::RigidTy(RigidTy::FnDef(def, args)) = func.ty(body.locals()).ok()?.kind() else {
        return None;
    };
    Instance::resolve(def, &args).ok()
}

fn is_closure_instance(tcx: TyCtxt, inst: Instance) -> bool {
    tcx.is_closure_like(rustc_internal::internal(tcx, inst.def.def_id()))
}

fn is_loop_free_callee(tcx: TyCtxt, inst: Instance) -> bool {
    let Some(cbody) = instance_body(tcx, inst) else {
        return false;
    };
    cbody.spread_arg().is_none() && find_natural_loops(&cbody.blocks).is_empty()
}

fn peel_local_ref_in_block(block: &BasicBlock, ref_local: Local) -> Local {
    block
        .statements
        .iter()
        .rev()
        .find_map(|stmt| match &stmt.kind {
            StatementKind::Assign(lhs, Rvalue::Ref(_, _, rhs))
                if lhs.local == ref_local && rhs.projection.is_empty() =>
            {
                Some(rhs.local)
            }
            _ => None,
        })
        .unwrap_or(ref_local)
}

fn remove_storage_dead(body: &mut MutableBody, locals: &HashSet<Local>) {
    if locals.is_empty() {
        return;
    }
    for bb in 0..body.blocks().len() {
        let stmts = &body.blocks()[bb].statements;
        if stmts
            .iter()
            .any(|s| matches!(s.kind, StatementKind::StorageDead(l) if locals.contains(&l)))
        {
            let filtered: Vec<_> = stmts
                .iter()
                .filter(|s| !matches!(s.kind, StatementKind::StorageDead(l) if locals.contains(&l)))
                .cloned()
                .collect();
            body.replace_statements(&SourceInstruction::Terminator { bb }, filtered);
        }
    }
}

/// Computes natural loops reachable from `bb = 0` reusing `LoopContractPass::immediate_dominators`.
fn find_natural_loops(blocks: &[BasicBlock]) -> Vec<NaturalLoop> {
    let n = blocks.len();
    if n == 0 {
        return Vec::new();
    }
    let (idom, rpo_num) = LoopContractPass::immediate_dominators(blocks);
    let mut preds = vec![Vec::new(); n];
    for (bb, block) in blocks.iter().enumerate() {
        if rpo_num[bb] == usize::MAX {
            continue;
        }
        for succ in block.terminator.successors() {
            if succ < n && rpo_num[succ] != usize::MAX {
                preds[succ].push(bb);
            }
        }
    }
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
    for (u, block) in blocks.iter().enumerate() {
        if rpo_num[u] == usize::MAX {
            continue;
        }
        for succ in block.terminator.successors() {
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
    if let Operand::Copy(p) | Operand::Move(p) = op {
        remap_place(p, local_map);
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
        Rvalue::Aggregate(_, ops) => ops.iter_mut().for_each(|op| remap_operand(op, local_map)),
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
        | StatementKind::StorageAlloc(l) => *l = local_map[*l],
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
        | TerminatorKind::Assert { target, .. }
        | TerminatorKind::Call { target: Some(target), .. } => {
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

/// Inlines the `TerminatorKind::Call` at `call_bb` into `body`, returning `(inlined_bbs, inlined_locals)`.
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
    let TyKind::RigidTy(RigidTy::FnDef(def, fn_args)) = func.ty(body.locals()).ok()?.kind() else {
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

    let local_map: Vec<Local> = callee_body
        .locals()
        .iter()
        .map(|ldecl| body.new_local(ldecl.ty, ldecl.span, ldecl.mutability))
        .collect();
    // Return place (`_0`) and parameters (`_1..=expected_args`) need explicit `StorageLive`/
    // `StorageDead` markers once inlined so dangling references are caught after return/unwind.
    let header_locals: Vec<Local> =
        local_map.iter().take(expected_args.saturating_add(1)).copied().collect();

    let base_bb = body.blocks().len();
    let bb_map: Vec<BasicBlockIdx> = (0..callee_body.blocks.len()).map(|i| base_bb + i).collect();
    let frame_unwind_bb = base_bb + callee_body.blocks.len();
    let needs_frame_cleanup =
        matches!(caller_unwind, UnwindAction::Cleanup(_) | UnwindAction::Continue);
    let continued_unwind =
        if needs_frame_cleanup { UnwindAction::Cleanup(frame_unwind_bb) } else { caller_unwind };

    for mut block in callee_body.blocks {
        block.statements.iter_mut().for_each(|stmt| remap_statement(stmt, &local_map));
        block.terminator.source_info.scope = 0;
        let term_span = block.terminator.source_info.span;
        match &mut block.terminator.kind {
            TerminatorKind::Goto { target } => *target = bb_map[*target],
            TerminatorKind::SwitchInt { discr, targets } => {
                remap_operand(discr, &local_map);
                let new_branches: Vec<_> =
                    targets.branches().map(|(v, b)| (v, bb_map[b])).collect();
                *targets = SwitchTargets::new(new_branches, bb_map[targets.otherwise()]);
            }
            TerminatorKind::Drop { place, target, unwind } => {
                remap_place(place, &local_map);
                *target = bb_map[*target];
                remap_unwind(unwind, &bb_map, continued_unwind);
            }
            TerminatorKind::Call { func, args, destination, target, unwind } => {
                remap_operand(func, &local_map);
                args.iter_mut().for_each(|arg| remap_operand(arg, &local_map));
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
            TerminatorKind::Resume if needs_frame_cleanup => {
                block.terminator.kind = TerminatorKind::Goto { target: frame_unwind_bb };
            }
            TerminatorKind::Resume
            | TerminatorKind::Abort
            | TerminatorKind::Unreachable
            | TerminatorKind::InlineAsm { .. } => {}
        }
        body.push_raw_bb(block);
    }
    if needs_frame_cleanup {
        let unwind_stmts = header_locals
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

    // Bind call arguments into callee parameter locals, then jump to callee entry.
    let mut call_stmts = body.blocks()[call_bb].statements.clone();
    for &local in &header_locals {
        call_stmts.push(Statement {
            kind: StatementKind::StorageLive(local),
            source_info: synthetic_source_info(call_span),
        });
    }
    if is_closure_instance(tcx, callee)
        && args.len() == 2
        && let Ok(tup_ty) = args[1].ty(body.locals())
        && let TyKind::RigidTy(RigidTy::Tuple(elem_tys)) = tup_ty.kind()
        && elem_tys.len() + 1 == expected_args
    {
        // Rust-call ABI for closures: `args[0]` is `&[mut] closure`, `args[1]` is an argument tuple.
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
            call_stmts.push(Statement {
                kind: StatementKind::Assign(
                    Place::from(local_map[1 + idx]),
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

/// Returns true iff `ty` is a closure (or single-field non-Drop wrapper such as `FromFn`) whose
/// captured upvars are all references, ZSTs, or recursively immutable-upvar closures, and whose
/// `FnMut::call_mut` body never mutates its own capture slots directly.
fn closure_captures_are_immutable(tcx: TyCtxt, ty: Ty, depth: usize) -> bool {
    if depth > 8 {
        return false;
    }
    if let TyKind::RigidTy(RigidTy::Adt(stable_adt, stable_args)) = ty.kind() {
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
            if is_zst(fty) {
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
    let rustc_middle::ty::TyKind::Closure(def_id, args) = rustc_internal::internal(tcx, ty).kind()
    else {
        return false;
    };
    let rustc_middle::ty::TyKind::Tuple(upvars) = args.as_closure().tupled_upvars_ty().kind()
    else {
        return false;
    };
    let all_upvars_ok = upvars.iter().all(|u| {
        let stable_u = rustc_internal::stable(u);
        is_zst(stable_u)
            || match stable_u.kind() {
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

    let stable_inst = rustc_internal::stable(rustc_middle::ty::Instance::resolve_closure(
        tcx,
        def_id,
        args,
        rustc_middle::ty::ClosureKind::FnMut,
    ));
    let Some(body) = instance_body(tcx, stable_inst) else {
        return false;
    };
    // `(*_1).field` (<= 1 deref) mutates a capture slot; `*((*_1).field)` only mutates the pointee.
    let mutates_self_field = |p: &Place| -> bool {
        p.local == 1
            && p.projection.iter().filter(|e| matches!(e, ProjectionElem::Deref)).count() <= 1
    };
    let mut nested_closure_mut_borrows: HashSet<Local> = HashSet::new();
    for block in &body.blocks {
        for stmt in &block.statements {
            if let StatementKind::Assign(lhs, rv) = &stmt.kind {
                if mutates_self_field(lhs) {
                    return false;
                }
                if let Some(rhs) = is_mut_borrow_rvalue(rv)
                    && mutates_self_field(rhs)
                {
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
    nested_closure_mut_borrows.is_empty()
        || nested_borrows_used_only_as_closure_receivers(tcx, &body, &nested_closure_mut_borrows)
}

/// Verifies that every local in `borrows` is only ever used as the `args[0]` receiver of a
/// closure invocation (never e.g. passed to `mem::swap` or written through).
fn nested_borrows_used_only_as_closure_receivers(
    tcx: TyCtxt,
    body: &Body,
    borrows: &HashSet<Local>,
) -> bool {
    struct Checker<'a, 'tcx> {
        tcx: TyCtxt<'tcx>,
        body: &'a Body,
        borrows: &'a HashSet<Local>,
        def_seen: HashSet<Local>,
        bad: bool,
    }
    impl MirVisitor for Checker<'_, '_> {
        fn visit_statement(&mut self, stmt: &Statement, location: Location) {
            if matches!(
                stmt.kind,
                StatementKind::StorageLive(_) | StatementKind::StorageDead(_) | StatementKind::Nop
            ) {
                return;
            }
            if let StatementKind::Assign(lhs, rv) = &stmt.kind
                && lhs.projection.is_empty()
                && self.borrows.contains(&lhs.local)
                && self.def_seen.insert(lhs.local)
            {
                self.visit_rvalue(rv, location);
                return;
            }
            self.super_statement(stmt, location);
        }

        fn visit_terminator(&mut self, term: &Terminator, location: Location) {
            if let TerminatorKind::Call { func, args, destination, .. } = &term.kind
                && func.ty(self.body.locals()).ok().is_some_and(|fty| {
                    let TyKind::RigidTy(RigidTy::FnDef(def, fn_args)) = fty.kind() else {
                        return false;
                    };
                    Instance::resolve(def, &fn_args)
                        .ok()
                        .is_some_and(|inst| is_closure_instance(self.tcx, inst))
                })
            {
                self.visit_operand(func, location);
                if self.borrows.contains(&destination.local)
                    || destination.projection.iter().any(
                        |pe| matches!(pe, ProjectionElem::Index(l) if self.borrows.contains(l)),
                    )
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
            self.super_terminator(term, location);
        }

        fn visit_local(&mut self, local: &Local, _ptx: PlaceContext, _loc: Location) {
            if self.borrows.contains(local) {
                self.bad = true;
            }
        }
    }
    let mut checker = Checker { tcx, body, borrows, def_seen: HashSet::new(), bad: false };
    checker.visit_body(body);
    !checker.bad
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
        let Ok(TyKind::RigidTy(RigidTy::FnDef(def, _))) =
            func.ty(body.locals()).map(|ty| ty.kind())
        else {
            return false;
        };
        KaniAttributes::for_def_id(tcx, def.def_id()).fn_marker() == Some(marker_sym)
    })
}

fn collect_markers_and_boundaries(
    tcx: TyCtxt,
    body: &MutableBody,
    marker_sym: Symbol,
    boundary_sym: Symbol,
) -> (Vec<CalleeMarker>, HashMap<String, (BasicBlockIdx, BasicBlockIdx)>) {
    let mut markers = Vec::new();
    let mut boundary_calls = HashMap::new();
    for (bb_idx, block) in body.blocks().iter().enumerate() {
        let TerminatorKind::Call { func, args, destination, target: Some(after_bb), .. } =
            &block.terminator.kind
        else {
            continue;
        };
        let Ok(TyKind::RigidTy(RigidTy::FnDef(def, _))) =
            func.ty(body.locals()).map(|ty| ty.kind())
        else {
            continue;
        };
        let marker = KaniAttributes::for_def_id(tcx, def.def_id()).fn_marker();
        let full_name = def.name();
        let short_name = full_name.rsplit("::").next().unwrap_or("");
        if marker == Some(marker_sym)
            && args.len() == 2
            && let Some(loop_id) = short_name.strip_prefix("kani_register_callee_loop_contract")
        {
            markers.push(CalleeMarker {
                reg_bb: bb_idx,
                inv_ref_arg: args[0].clone(),
                modifies_arg: args[1].clone(),
                reg_dest: destination.clone(),
                after_bb: *after_bb,
                reg_span: block.terminator.source_info.span,
                loop_id: loop_id.to_string(),
            });
        } else if marker == Some(boundary_sym)
            && args.len() == 1
            && let Some(loop_id) = short_name.strip_prefix("kani_callee_loop_call_boundary")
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
    (markers, boundary_calls)
}

/// Extracts `(inv_local, modifies_local)` from a marker call and strips `StorageDead` for them
/// so the invariant closure and modifies binding remain live across the inlined loop.
fn extract_and_keep_marker_locals(
    body: &mut MutableBody,
    marker: &CalleeMarker,
) -> Option<(Local, Option<Local>)> {
    let reg_block = &body.blocks()[marker.reg_bb];
    let inv_ref_local = match &marker.inv_ref_arg {
        Operand::Copy(p) | Operand::Move(p) if p.projection.is_empty() => p.local,
        _ => return None,
    };
    let inv_local = peel_local_ref_in_block(reg_block, inv_ref_local);

    let modifies_ref_local = match &marker.modifies_arg {
        Operand::Copy(p) | Operand::Move(p) if p.projection.is_empty() => Some(p.local),
        _ => None,
    };
    let modifies_local = modifies_ref_local.and_then(|mref| {
        let inner = peel_local_ref_in_block(reg_block, mref);
        let is_explicit = body.var_debug_info().iter().any(|info| {
            info.name == "kani_callee_loop_modifies"
                && matches!(
                    &info.value,
                    VarDebugInfoContents::Place(p) if p.local == inner && p.projection.is_empty()
                )
        });
        if is_explicit {
            return Some(inner);
        }
        let ty = body.locals()[inner].ty;
        let peeled = match ty.kind() {
            TyKind::RigidTy(RigidTy::Ref(_, pointee, _)) => pointee,
            _ => ty,
        };
        let is_unit = matches!(peeled.kind(), TyKind::RigidTy(RigidTy::Tuple(ts)) if ts.is_empty());
        (!is_unit).then_some(inner)
    });

    let mut keep_alive = HashSet::from([inv_local, inv_ref_local]);
    keep_alive.extend(modifies_ref_local);
    keep_alive.extend(modifies_local);
    remove_storage_dead(body, &keep_alive);
    Some((inv_local, modifies_local))
}

/// Iteratively inlines the loop-reaching call chain starting at `first_call_bb` until a natural
/// loop is exposed inside the inlined blocks.
fn inline_until_natural_loop(
    tcx: TyCtxt,
    body: &mut MutableBody,
    stubs: &Stubs,
    first_call_bb: BasicBlockIdx,
    marker_sym: Symbol,
    reg_span: rustc_public::ty::Span,
) -> Option<InlinedLoop> {
    const MAX_INLINE_DEPTH: usize = 10;
    let mut inlined_bbs: HashSet<BasicBlockIdx> = HashSet::new();
    let mut inlined_locals: Vec<Local> = Vec::new();
    let mut call_to_inline = Some(first_call_bb);

    for step in 0..MAX_INLINE_DEPTH {
        let cbb = call_to_inline?;
        if call_uses_transformed_callee(tcx, body, stubs, cbb) {
            tcx.dcx().span_err(
                rustc_internal::internal(tcx, reg_span),
                "call-site `#[kani::loop_invariant]` does not support callees with function \
                 contracts or stubs",
            );
            return None;
        }
        let (new_bbs, new_locals) = inline_call_in_body(tcx, body, cbb, stubs)?;
        if body_blocks_contain_callee_marker(tcx, body, &new_bbs, marker_sym) {
            tcx.dcx().span_err(
                rustc_internal::internal(tcx, reg_span),
                "nested call-site `#[kani::loop_invariant]` inside an annotated callee is not \
                 supported",
            );
            return None;
        }
        inlined_bbs.extend(new_bbs.iter().copied());
        inlined_locals.extend(new_locals.iter().copied());

        if let Some((head, blocks, latches)) = find_natural_loops(body.blocks())
            .into_iter()
            .find(|(head, _, _)| inlined_bbs.contains(head))
        {
            return Some(InlinedLoop { head, blocks, latches, inlined_bbs, inlined_locals });
        }

        let rem = MAX_INLINE_DEPTH.saturating_sub(step + 1);
        call_to_inline = new_bbs.into_iter().find(|&bb| {
            call_callee_instance(body, bb)
                .is_some_and(|inst| callee_reaches_loop(tcx, inst, rem, &mut HashSet::new()))
        });
    }

    tcx.dcx().span_err(
        rustc_internal::internal(tcx, reg_span),
        "call-site `#[kani::loop_invariant]` could not expose a loop after inlining the callee",
    );
    None
}

/// For any immutable-upvar closure local `f`, rewrites `r = &mut f` inside `loop_blocks` (when
/// `r` is used as a `FnMut::call_mut` receiver) into `f_tmp = Copy(f); r = &mut f_tmp;` so CBMC
/// never havocs `f`'s captured reference fields to NULL.
fn rewrite_immutable_closure_borrows(
    tcx: TyCtxt,
    body: &mut MutableBody,
    loop_blocks: &HashSet<BasicBlockIdx>,
    immut_closures: &HashSet<Local>,
) -> HashSet<Local> {
    let mut synthetic_copies = HashSet::new();
    if immut_closures.is_empty() {
        return synthetic_copies;
    }

    let mut closure_call_args: HashSet<Local> = HashSet::new();
    let mut loop_assign_count: HashMap<Local, usize> = HashMap::new();
    for &bb in loop_blocks {
        let block = &body.blocks()[bb];
        for stmt in &block.statements {
            if let StatementKind::Assign(lhs, _) = &stmt.kind {
                *loop_assign_count.entry(lhs.local).or_insert(0) += 1;
            }
        }
        if let TerminatorKind::Call { args, .. } = &block.terminator.kind
            && args.len() == 2
            && call_callee_instance(body, bb).is_some_and(|inst| is_closure_instance(tcx, inst))
            && let Some(Operand::Copy(p) | Operand::Move(p)) = args.first()
            && p.projection.is_empty()
        {
            closure_call_args.insert(p.local);
        }
    }

    for &bb in loop_blocks {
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
                let span = stmt.source_info.span;
                let tmp = body.new_local(body.locals()[f_local].ty, span, Mutability::Mut);
                synthetic_copies.insert(tmp);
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
    synthetic_copies
}

/// Inlines loop-free closure calls inside `inlined.blocks` (up to depth 2, e.g. `for_each`'s
/// `call` adapter + user closure) so writes through captured `&mut` references appear directly in
/// the loop.
fn inline_loop_free_closures(
    tcx: TyCtxt,
    body: &mut MutableBody,
    stubs: &Stubs,
    inlined: &mut InlinedLoop,
    marker_sym: Symbol,
    reg_span: rustc_public::ty::Span,
) {
    for _ in 0..2 {
        let closure_call_bbs: Vec<BasicBlockIdx> = inlined
            .blocks
            .iter()
            .copied()
            .filter(|&bb| {
                matches!(&body.blocks()[bb].terminator.kind, TerminatorKind::Call { args, .. } if args.len() == 2)
                    && call_callee_instance(body, bb).is_some_and(|inst| {
                        is_closure_instance(tcx, inst) && is_loop_free_callee(tcx, inst)
                    })
            })
            .collect();
        if closure_call_bbs.is_empty() {
            break;
        }
        let mut did_inline = false;
        for cbb in closure_call_bbs {
            if let Some((new_bbs, new_locals)) = inline_call_in_body(tcx, body, cbb, stubs) {
                if body_blocks_contain_callee_marker(tcx, body, &new_bbs, marker_sym) {
                    tcx.dcx().span_err(
                        rustc_internal::internal(tcx, reg_span),
                        "nested call-site `#[kani::loop_invariant]` inside an annotated callee is \
                         not supported",
                    );
                }
                inlined.inlined_bbs.extend(new_bbs.iter().copied());
                inlined.inlined_locals.extend(new_locals.iter().copied());
                did_inline = true;
            }
        }
        if !did_inline {
            break;
        }
        if let Some((_, updated_blocks, updated_latches)) =
            find_natural_loops(body.blocks()).into_iter().find(|(h, _, _)| *h == inlined.head)
        {
            inlined.blocks = updated_blocks;
            inlined.latches = updated_latches;
        }
    }
}

/// Propagates immutable closure capture references (`(*self_closure).field`) inside
/// `inlined.blocks` back to their pre-loop referent/local and folds `*tmp = val` -> `acc = val`
/// so CBMC's loop assigns inference retains alias information through nested combinator adapters.
fn propagate_closure_captures(
    tcx: TyCtxt,
    body: &mut MutableBody,
    stubs: &Stubs,
    inlined: &mut InlinedLoop,
    immut_closures: &HashSet<Local>,
    synthetic_closure_copies: &HashSet<Local>,
) {
    if immut_closures.is_empty() {
        return;
    }

    // Inline pre-loop adapter factories (e.g. `for_each::call`, `try_for_each::check`) that
    // construct an immutable-upvar closure, exposing their `Rvalue::Aggregate`.
    let factory_call_bbs: Vec<BasicBlockIdx> = inlined
        .inlined_bbs
        .iter()
        .copied()
        .filter(|bb| !inlined.blocks.contains(bb))
        .filter(|&bb| {
            let TerminatorKind::Call { destination, .. } = &body.blocks()[bb].terminator.kind
            else {
                return false;
            };
            destination.projection.is_empty()
                && immut_closures.contains(&destination.local)
                && call_callee_instance(body, bb).is_some_and(|inst| is_loop_free_callee(tcx, inst))
        })
        .collect();
    for fbb in factory_call_bbs {
        if let Some((new_bbs, new_locals)) = inline_call_in_body(tcx, body, fbb, stubs) {
            inlined.inlined_bbs.extend(new_bbs.iter().copied());
            inlined.inlined_locals.extend(new_locals.iter().copied());
        }
    }

    let loop_blocks = &inlined.blocks;

    let mut assign_count: HashMap<Local, usize> = HashMap::new();
    let mut mutably_aliased: HashSet<Local> = HashSet::new();
    let mut aggr_fields: HashMap<(Local, usize), Local> = HashMap::new();
    let mut copy_alias: HashMap<Local, Local> = HashMap::new();
    let mut ref_place_alias: HashMap<Local, Place> = HashMap::new();
    for block in body.blocks() {
        for stmt in &block.statements {
            if let StatementKind::Assign(lhs, rv) = &stmt.kind {
                if let Some(rhs) = is_mut_borrow_rvalue(rv)
                    && !rhs.projection.iter().any(|p| matches!(p, ProjectionElem::Deref))
                    && !(rhs.projection.is_empty() && synthetic_closure_copies.contains(&rhs.local))
                {
                    mutably_aliased.insert(rhs.local);
                }
                if !lhs.projection.is_empty() {
                    if !lhs.projection.iter().any(|p| matches!(p, ProjectionElem::Deref)) {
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

    let is_single_unaliased = |l: Local| -> bool {
        assign_count.get(&l).copied().unwrap_or(0) <= 1 && !mutably_aliased.contains(&l)
    };
    let resolve_capture_place = |p: &Place| -> Option<Local> {
        if p.projection.is_empty() {
            return None;
        }
        let mut cur = p.local;
        let mut proj_queue: VecDeque<ProjectionElem> = p.projection.iter().cloned().collect();
        let mut saw_closure_field = false;
        for _ in 0..32 {
            while is_single_unaliased(cur)
                && let Some(&next_l) = copy_alias.get(&cur)
            {
                cur = next_l;
            }
            let Some(elem) = proj_queue.pop_front() else {
                return (saw_closure_field && !mutably_aliased.contains(&cur)).then_some(cur);
            };
            match elem {
                ProjectionElem::Deref if is_single_unaliased(cur) => {
                    let target = ref_place_alias.get(&cur)?;
                    cur = target.local;
                    for pe in target.projection.iter().rev() {
                        proj_queue.push_front(pe.clone());
                    }
                }
                ProjectionElem::Field(idx, _)
                    if is_single_unaliased(cur)
                        && (immut_closures.contains(&cur)
                            || closure_captures_are_immutable(tcx, body.locals()[cur].ty, 0)) =>
                {
                    cur = *aggr_fields.get(&(cur, idx))?;
                    saw_closure_field = true;
                }
                _ => return None,
            }
        }
        None
    };

    let mut extra_keep_alive = HashSet::new();
    let mut rewritten_ref_targets: HashMap<Local, Place> = HashMap::new();
    let mut pending_edits: Vec<(BasicBlockIdx, Vec<Statement>)> = Vec::new();
    let region_cap = Region { kind: RegionKind::ReErased };
    for &bb in loop_blocks {
        let mut stmts = body.blocks()[bb].statements.clone();
        let mut did_edit = false;
        for stmt in &mut stmts {
            let StatementKind::Assign(lhs, rv) = &mut stmt.kind else {
                continue;
            };
            let rhs_place = match rv {
                Rvalue::Use(Operand::Copy(p) | Operand::Move(p), _) | Rvalue::CopyForDeref(p) => {
                    Some(p.clone())
                }
                _ => None,
            };
            let Some(orig_l) = rhs_place.and_then(|rp| resolve_capture_place(&rp)) else {
                continue;
            };
            if assign_count.get(&orig_l).copied().unwrap_or(0) > 1 {
                continue;
            }
            let lhs_ty = lhs.ty(body.locals()).ok();
            if let Some(root_p) = ref_place_alias.get(&orig_l)
                && let Some(TyKind::RigidTy(RigidTy::Ref(_, _, mutbl))) = lhs_ty.map(|t| t.kind())
            {
                let bk = match mutbl {
                    Mutability::Mut => {
                        BorrowKind::Mut { kind: rustc_public::mir::MutBorrowKind::Default }
                    }
                    Mutability::Not => BorrowKind::Shared,
                };
                *rv = Rvalue::Ref(region_cap.clone(), bk, root_p.clone());
                if lhs.projection.is_empty()
                    && assign_count.get(&lhs.local).copied().unwrap_or(0) <= 1
                {
                    rewritten_ref_targets.insert(lhs.local, root_p.clone());
                }
                did_edit = true;
            } else if lhs_ty == Some(body.locals()[orig_l].ty) {
                *rv = Rvalue::Use(Operand::Copy(Place::from(orig_l)), WithRetag::No);
                extra_keep_alive.insert(orig_l);
                did_edit = true;
            }
        }
        if did_edit {
            pending_edits.push((bb, stmts));
        }
    }
    for (bb, stmts) in pending_edits {
        body.replace_statements(&SourceInstruction::Terminator { bb }, stmts);
    }

    fold_rewritten_ref_derefs(body, loop_blocks, &rewritten_ref_targets);
    remove_storage_dead(body, &extra_keep_alive);
}

fn fold_rewritten_ref_derefs(
    body: &mut MutableBody,
    loop_blocks: &HashSet<BasicBlockIdx>,
    rewritten_ref_targets: &HashMap<Local, Place>,
) {
    if rewritten_ref_targets.is_empty() {
        return;
    }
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
    let fold_op = |op: &mut Operand| -> bool {
        match op {
            Operand::Copy(p) | Operand::Move(p) => fold_place(p),
            _ => false,
        }
    };
    for &bb in loop_blocks {
        let mut stmts = body.blocks()[bb].statements.clone();
        let mut did_fold = false;
        for stmt in &mut stmts {
            if let StatementKind::Assign(lhs, rv) = &mut stmt.kind {
                did_fold |= fold_place(lhs);
                match rv {
                    Rvalue::Use(op, _) | Rvalue::UnaryOp(_, op) | Rvalue::Cast(_, op, _) => {
                        did_fold |= fold_op(op);
                    }
                    Rvalue::Ref(_, _, p)
                    | Rvalue::Reborrow(_, _, p)
                    | Rvalue::AddressOf(_, p)
                    | Rvalue::CopyForDeref(p)
                    | Rvalue::Discriminant(p)
                    | Rvalue::Len(p) => did_fold |= fold_place(p),
                    Rvalue::BinaryOp(_, a, b) | Rvalue::CheckedBinaryOp(_, a, b) => {
                        did_fold |= fold_op(a);
                        did_fold |= fold_op(b);
                    }
                    _ => {}
                }
            }
        }
        if did_fold {
            body.replace_statements(&SourceInstruction::Terminator { bb }, stmts);
        }
    }
}

/// Maps `&mut T`/`*mut T` locals initialized outside the loop back to their pre-loop root local,
/// and collects all locals written or mutably borrowed inside `loop_blocks`.
fn analyze_loop_writes(
    body: &MutableBody,
    loop_blocks: &HashSet<BasicBlockIdx>,
) -> (HashMap<Local, Local>, HashSet<Local>) {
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
                        RigidTy::Ref(_, _, Mutability::Mut) | RigidTy::RawPtr(_, Mutability::Mut)
                    )
                )
            {
                let rhs = is_mut_borrow_rvalue(rv).or(match rv {
                    Rvalue::Use(Operand::Copy(r) | Operand::Move(r), _) => Some(r),
                    _ => None,
                });
                if let Some(r) = rhs
                    && r.projection.is_empty()
                {
                    ref_origin.entry(lhs.local).or_insert(r.local);
                }
            }
        }
    }
    let resolve = |mut l: Local| -> Local {
        let mut seen = HashSet::new();
        while seen.insert(l)
            && let Some(&orig) = ref_origin.get(&l)
        {
            l = orig;
        }
        l
    };

    let mut written = HashSet::new();
    for &bb in loop_blocks {
        let block = &body.blocks()[bb];
        for stmt in &block.statements {
            if let StatementKind::Assign(lhs, rv) = &stmt.kind {
                written.insert(lhs.local);
                if lhs.projection.iter().any(|e| matches!(e, ProjectionElem::Deref)) {
                    written.insert(resolve(lhs.local));
                }
                if let Some(rhs) = is_mut_borrow_rvalue(rv) {
                    written.insert(rhs.local);
                    written.insert(resolve(rhs.local));
                }
            }
        }
        if let TerminatorKind::Call { args, destination, .. } = &block.terminator.kind {
            written.insert(destination.local);
            for arg in args {
                if let Operand::Copy(p) | Operand::Move(p) = arg
                    && p.projection.is_empty()
                    && matches!(
                        body.locals()[p.local].ty.kind(),
                        TyKind::RigidTy(RigidTy::Ref(_, _, Mutability::Mut))
                    )
                {
                    written.insert(resolve(p.local));
                }
            }
        }
    }
    (ref_origin, written)
}

fn find_iterator_local(
    tcx: TyCtxt,
    body: &MutableBody,
    loop_blocks: &HashSet<BasicBlockIdx>,
) -> Option<Local> {
    let iter_trait = tcx.get_diagnostic_item(sym::Iterator);
    for &bb in loop_blocks {
        let block = &body.blocks()[bb];
        if let TerminatorKind::Call { func, args, .. } = &block.terminator.kind
            && let Ok(TyKind::RigidTy(RigidTy::FnDef(def, _))) =
                func.ty(body.locals()).map(|ty| ty.kind())
            && let def_id = rustc_internal::internal(tcx, def.def_id())
            && tcx.item_name(def_id).as_str() == "next"
            && (iter_trait.is_none() || tcx.trait_of_assoc(def_id) == iter_trait)
            && let Some(Operand::Copy(arg_p) | Operand::Move(arg_p)) = args.first()
            && arg_p.projection.is_empty()
        {
            return Some(peel_local_ref_in_block(block, arg_p.local));
        }
    }
    None
}

/// Orders `SwitchInt` branches inside `loop_blocks` so exit targets precede in-loop targets,
/// keeping all loop blocks contiguous before exit/return `DEAD` instructions in reverse postorder.
fn order_loop_exit_branches(body: &mut MutableBody, loop_blocks: &HashSet<BasicBlockIdx>) {
    for &bb in loop_blocks {
        if let TerminatorKind::SwitchInt { discr, targets } = &body.blocks()[bb].terminator.kind {
            let orig: Vec<_> = targets.branches().collect();
            let mut sorted = orig.clone();
            sorted.sort_by_key(|&(_, target)| loop_blocks.contains(&target));
            if sorted != orig {
                let mut term = body.blocks()[bb].terminator.clone();
                term.kind = TerminatorKind::SwitchInt {
                    discr: discr.clone(),
                    targets: SwitchTargets::new(sorted, targets.otherwise()),
                };
                body.replace_terminator(&SourceInstruction::Terminator { bb }, term);
            }
        }
    }
}

fn match_local_to_ref_ty(
    body: &MutableBody,
    ref_ty: Ty,
    local: Local,
) -> Option<(Local, Ty, bool)> {
    let TyKind::RigidTy(RigidTy::Ref(_, pointee, _)) = ref_ty.kind() else {
        return None;
    };
    let lty = body.locals()[local].ty;
    if lty == pointee {
        Some((local, pointee, false))
    } else if matches!(lty.kind(), TyKind::RigidTy(RigidTy::Ref(_, inner, Mutability::Mut)) if inner == pointee)
    {
        Some((local, pointee, true))
    } else {
        None
    }
}

/// Matches the invariant closure's 0, 1, or 2 `&T` parameters to inlined loop-state locals and
/// wires a dedicated `preheader_bb` and `latch_bb` calling `run_callee_loop_contract_{0,1,2}`.
fn wire_preheader_and_latch(
    pass: &LoopContractPass,
    tcx: TyCtxt,
    body: &mut MutableBody,
    inv_local: Local,
    inlined: &InlinedLoop,
    loop_written_locals: &HashSet<Local>,
    reg_span: rustc_public::ty::Span,
) -> Option<Instance> {
    let loop_head = inlined.head;
    let loop_blocks = &inlined.blocks;
    let latches = &inlined.latches;
    let inlined_locals = &inlined.inlined_locals;
    let inv_ty = body.locals()[inv_local].ty;
    let rustc_middle::ty::TyKind::Closure(_, closure_args) =
        rustc_internal::internal(tcx, inv_ty).kind()
    else {
        return None;
    };
    let sig = closure_args.as_closure().sig().skip_binder();
    let rustc_middle::ty::TyKind::Tuple(param_tuple) = sig.inputs()[0].kind() else {
        return None;
    };
    let param_tys: Vec<Ty> = param_tuple.iter().map(rustc_internal::stable).collect();

    let inlined_set: HashSet<Local> = inlined_locals.iter().copied().collect();
    let defined_before_loop: HashSet<Local> = body
        .blocks()
        .iter()
        .enumerate()
        .filter(|(bb, _)| !loop_blocks.contains(bb))
        .flat_map(|(_, b)| {
            b.statements.iter().filter_map(|s| match &s.kind {
                StatementKind::Assign(p, _) if inlined_set.contains(&p.local) => Some(p.local),
                _ => None,
            })
        })
        .collect();
    let find_matching = |ref_ty: Ty, exclude: Option<Local>, body: &MutableBody| {
        let candidates: Vec<_> = inlined_locals
            .iter()
            .copied()
            .filter(|&l| Some(l) != exclude)
            .filter_map(|l| match_local_to_ref_ty(body, ref_ty, l))
            .collect();
        candidates
            .iter()
            .copied()
            .find(|(l, _, _)| defined_before_loop.contains(l) && loop_written_locals.contains(l))
            .or_else(|| {
                candidates.iter().copied().find(|(l, _, _)| defined_before_loop.contains(l))
            })
            .or_else(|| candidates.first().copied())
    };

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
        let target = if is_mut_ref {
            Place { local, projection: vec![ProjectionElem::Deref] }
        } else {
            Place::from(local)
        };
        stmts.push(Statement {
            kind: StatementKind::Assign(
                Place::from(ref_local),
                Rvalue::Ref(region.clone(), BorrowKind::Shared, target),
            ),
            source_info: synthetic_source_info(reg_span),
        });
        Operand::Copy(Place::from(ref_local))
    };

    let inv_ref_op = make_shared_ref(body, &mut preheader_stmts, inv_local, inv_ty, false);
    let (register_instance, call_args) = match param_tys.len() {
        0 => {
            let inst = Instance::resolve(
                pass.run_callee_contract_0.unwrap(),
                &GenericArgs(vec![GenericArgKind::Type(inv_ty)]),
            )
            .unwrap();
            (inst, vec![inv_ref_op])
        }
        1 => {
            let Some((acc_l, acc_ty, acc_is_ref)) = find_matching(param_tys[0], None, body) else {
                tcx.dcx().span_err(
                    rustc_internal::internal(tcx, reg_span),
                    "call-site `#[kani::loop_invariant]` could not match its parameter to a loop \
                     state variable in the callee",
                );
                return None;
            };
            let acc_op = make_shared_ref(body, &mut preheader_stmts, acc_l, acc_ty, acc_is_ref);
            let inst = Instance::resolve(
                pass.run_callee_contract_1.unwrap(),
                &GenericArgs(vec![GenericArgKind::Type(inv_ty), GenericArgKind::Type(acc_ty)]),
            )
            .unwrap();
            (inst, vec![inv_ref_op, acc_op])
        }
        2 => {
            let iter_match = find_iterator_local(tcx, body, loop_blocks)
                .and_then(|il| match_local_to_ref_ty(body, param_tys[1], il))
                .or_else(|| find_matching(param_tys[1], None, body));
            let Some((it_l, it_ty, it_is_ref)) = iter_match else {
                tcx.dcx().span_err(
                    rustc_internal::internal(tcx, reg_span),
                    "call-site `#[kani::loop_invariant]` could not match its second parameter to \
                     the iterator in the callee loop",
                );
                return None;
            };
            let Some((acc_l, acc_ty, acc_is_ref)) = find_matching(param_tys[0], Some(it_l), body)
            else {
                tcx.dcx().span_err(
                    rustc_internal::internal(tcx, reg_span),
                    "call-site `#[kani::loop_invariant]` could not match its first parameter to \
                     the accumulator in the callee loop",
                );
                return None;
            };
            let acc_op = make_shared_ref(body, &mut preheader_stmts, acc_l, acc_ty, acc_is_ref);
            let it_op = make_shared_ref(body, &mut preheader_stmts, it_l, it_ty, it_is_ref);
            let inst = Instance::resolve(
                pass.run_callee_contract_2.unwrap(),
                &GenericArgs(vec![
                    GenericArgKind::Type(inv_ty),
                    GenericArgKind::Type(acc_ty),
                    GenericArgKind::Type(it_ty),
                ]),
            )
            .unwrap();
            (inst, vec![inv_ref_op, acc_op, it_op])
        }
        _ => return None,
    };

    let preheader_bb = body.push_raw_bb(BasicBlock {
        statements: preheader_stmts,
        terminator: Terminator {
            kind: TerminatorKind::Goto { target: loop_head },
            source_info: synthetic_source_info(reg_span),
        },
    });
    for bb_i in 0..preheader_bb {
        if !loop_blocks.contains(&bb_i)
            && body.blocks()[bb_i].terminator.successors().contains(&loop_head)
        {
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
    for &latch in latches {
        let mut term = body.blocks()[latch].terminator.clone();
        redirect_edge(&mut term, loop_head, latch_bb);
        body.replace_terminator(&SourceInstruction::Terminator { bb: latch }, term);
    }

    Some(register_instance)
}

/// Collects non-ZST inlined locals (and hidden caller-side temporaries mutably borrowed by the
/// inlined combinator) that are both written in the loop and referenced outside it.
fn collect_generated_callee_modifies(
    body: &MutableBody,
    loop_blocks: &HashSet<BasicBlockIdx>,
    inlined_locals: &[Local],
    immut_closures: &HashSet<Local>,
    loop_written_locals: &HashSet<Local>,
    ref_origin: &HashMap<Local, Local>,
) -> Vec<Local> {
    struct OutsideLocalCollector(HashSet<Local>);
    impl MirVisitor for OutsideLocalCollector {
        fn visit_statement(&mut self, stmt: &Statement, location: Location) {
            if matches!(
                stmt.kind,
                StatementKind::StorageLive(_) | StatementKind::StorageDead(_) | StatementKind::Nop
            ) {
                return;
            }
            self.super_statement(stmt, location);
        }
        fn visit_local(&mut self, local: &Local, _ptx: PlaceContext, _loc: Location) {
            self.0.insert(*local);
        }
    }
    let mut collector = OutsideLocalCollector(HashSet::new());
    for (bb, block) in body.blocks().iter().enumerate() {
        if !loop_blocks.contains(&bb) {
            collector.visit_basic_block(block);
        }
    }
    let used_outside = collector.0;

    let inlined_set: HashSet<Local> = inlined_locals.iter().copied().collect();
    let user_named_locals: HashSet<Local> = body
        .var_debug_info()
        .iter()
        .filter_map(|info| match &info.value {
            VarDebugInfoContents::Place(p) if p.projection.is_empty() => Some(p.local),
            _ => None,
        })
        .collect();
    let mut candidates: Vec<Local> = inlined_locals.to_vec();
    for &l in inlined_locals {
        if matches!(
            body.locals()[l].ty.kind(),
            TyKind::RigidTy(RigidTy::Ref(_, _, Mutability::Mut))
        ) {
            let mut orig = l;
            let mut seen = HashSet::new();
            while seen.insert(orig)
                && let Some(&next) = ref_origin.get(&orig)
            {
                orig = next;
            }
            if !inlined_set.contains(&orig) && !user_named_locals.contains(&orig) {
                candidates.push(orig);
            }
        }
    }
    let mut gen_locals: Vec<Local> = candidates
        .into_iter()
        .filter(|&l| {
            !immut_closures.contains(&l)
                && used_outside.contains(&l)
                && loop_written_locals.contains(&l)
                && !is_zst(body.locals()[l].ty)
        })
        .collect();
    gen_locals.sort_unstable();
    gen_locals.dedup();
    gen_locals
}

impl LoopContractPass {
    /// Detects call-site `kani_register_callee_loop_contract` markers (`kani#4893`), inlines the
    /// combinator wrapper chain until the callee's natural loop is exposed inside this body, and
    /// attaches the invariant closure (and optional `loop_modifies` clause) to that loop's latch.
    pub(super) fn transform_callee_loop_contracts(
        &mut self,
        tcx: TyCtxt,
        body: &mut MutableBody,
    ) -> bool {
        let marker_sym = Symbol::intern("kani_register_callee_loop_contract");
        let boundary_sym = Symbol::intern("kani_callee_loop_call_boundary");
        let (markers, boundary_calls) =
            collect_markers_and_boundaries(tcx, body, marker_sym, boundary_sym);
        if markers.is_empty() {
            return false;
        }

        let mut changed = false;
        for marker in markers {
            let Some((inv_local, modifies_local)) = extract_and_keep_marker_locals(body, &marker)
            else {
                continue;
            };

            // Replace the marker call with `_dest = true; goto after_bb;`.
            body.assign_to(
                marker.reg_dest,
                Rvalue::Use(
                    Operand::Constant(ConstOperand {
                        span: marker.reg_span,
                        user_ty: None,
                        const_: MirConst::from_bool(true),
                    }),
                    WithRetag::No,
                ),
                &mut SourceInstruction::Terminator { bb: marker.reg_bb },
                InsertPosition::Before,
            );
            body.replace_terminator(
                &SourceInstruction::Terminator { bb: marker.reg_bb },
                Terminator {
                    kind: TerminatorKind::Goto { target: marker.after_bb },
                    source_info: synthetic_source_info(marker.reg_span),
                },
            );

            // Unwrap the identity boundary call placed around the annotated call expression.
            let Some(&(first_call_bb, boundary_bb)) = boundary_calls.get(&marker.loop_id) else {
                tcx.dcx().span_err(
                    rustc_internal::internal(tcx, marker.reg_span),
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

            let Some(mut inlined) = inline_until_natural_loop(
                tcx,
                body,
                &self.stubs,
                first_call_bb,
                marker_sym,
                marker.reg_span,
            ) else {
                continue;
            };

            let immut_closures: HashSet<Local> = inlined
                .inlined_locals
                .iter()
                .copied()
                .filter(|&l| closure_captures_are_immutable(tcx, body.locals()[l].ty, 0))
                .collect();
            let synthetic_closure_copies =
                rewrite_immutable_closure_borrows(tcx, body, &inlined.blocks, &immut_closures);
            inline_loop_free_closures(
                tcx,
                body,
                &self.stubs,
                &mut inlined,
                marker_sym,
                marker.reg_span,
            );
            propagate_closure_captures(
                tcx,
                body,
                &self.stubs,
                &mut inlined,
                &immut_closures,
                &synthetic_closure_copies,
            );

            let (ref_origin, loop_written_locals) = analyze_loop_writes(body, &inlined.blocks);
            order_loop_exit_branches(body, &inlined.blocks);

            let Some(register_instance) = wire_preheader_and_latch(
                self,
                tcx,
                body,
                inv_local,
                &inlined,
                &loop_written_locals,
                marker.reg_span,
            ) else {
                continue;
            };

            if let Some(m_local) = modifies_local {
                self.loop_modifies_bindings.push((m_local, register_instance));
                let gen_locals = collect_generated_callee_modifies(
                    body,
                    &inlined.blocks,
                    &inlined.inlined_locals,
                    &immut_closures,
                    &loop_written_locals,
                    &ref_origin,
                );
                if !gen_locals.is_empty() {
                    self.generated_loop_modifies.push((register_instance, gen_locals));
                }
            }
            changed = true;
        }
        changed
    }
}
