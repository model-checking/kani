// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Check that the evaluation of a contract clause always falls through to the code after it.
//!
//! The contract macros evaluate some clauses in the code that they generate without a closure of
//! their own: the targets of `modifies` clauses in the closures of a function contract, and the
//! bindings of `loop_modifies`, `loop_decreases`, `on_entry` and `prev` (and, for a loop with
//! `prev`, one check of the invariant) in the function that contains the loop. A `break`,
//! `continue`, `return` or `?` there would leave that code, and skip the code after the clause on
//! that path, e.g. the body of the function or the loop, so the verification would miss the
//! failures in it. The macros reject such control flow when they see it, but not when it comes from
//! the expansion of another macro. So they put the evaluation of each such clause between a call of
//! a `kani_clause_start` marker and a call of a `kani_clause_end` marker with the same identifier
//! (see `clause_region` in `kani_macros`), and this check, which sees the code after the expansion
//! of all macros, reports a region with a path from its start that does not reach its end: a path
//! that returns from the function, that comes back to the start of the region, or that runs forever
//! without reaching the end.
//!
//! A path may stop at a call that does not return only if Kani reports the call as a failure: a
//! panic, an intrinsic such as `abort`, or a function each of whose paths ends in such a call, e.g.
//! `std::process::exit` and `std::process::abort`, which the standard library of Kani reports.
//! Any other call that does not return is a way to leave the region, since it may end the path
//! without a failure: the C library's `exit`, for example, which CBMC models with an assumption.

use crate::kani_middle::kani_functions::{KaniFunction, KaniHook, try_get_kani_function};
use crate::kani_middle::{attributes, is_panic_function};
use rustc_hir::def_id::DefId as InternalDefId;
use rustc_middle::ty::TyCtxt;
use rustc_public::mir::mono::{Instance, InstanceKind, MonoItem};
use rustc_public::mir::{BasicBlockIdx, Body, Operand, TerminatorKind};
use rustc_public::rustc_internal;
use rustc_public::ty::{FnDef, RigidTy, Span, TyKind};
use rustc_public::{CrateDef, DefId};
use std::collections::{HashMap, HashSet, VecDeque};

const START: &str = "kani_clause_start";
const END: &str = "kani_clause_end";

/// The kind of a region is the remainder of its identifier by this number, with the values of
/// `ClauseKind` in `kani_macros`.
const CLAUSE_KINDS: u64 = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Marker {
    Start,
    End,
}

/// Report every region of the reachable functions whose evaluation can leave it (see the module
/// documentation). Only the functions that define a marker, and their closures, can contain a
/// region, so only their bodies are checked, once for each definition.
pub fn check_clause_exits(tcx: TyCtxt, items: &[MonoItem]) {
    let mut markers: HashMap<FnDef, Option<Marker>> = HashMap::new();
    let instances: Vec<Instance> = items
        .iter()
        .filter_map(|item| if let MonoItem::Fn(instance) = item { Some(*instance) } else { None })
        .collect();
    // The definitions whose body may contain a region: the ones whose closures have the same
    // typeck root as the function in which a marker is defined.
    let roots: HashSet<InternalDefId> = instances
        .iter()
        .filter(|instance| attributes::fn_marker(instance.def).as_deref() == Some(START))
        .map(|instance| {
            let marker = rustc_internal::internal(tcx, instance.def.def_id());
            tcx.typeck_root_def_id(tcx.parent(marker))
        })
        .collect();
    if roots.is_empty() {
        return;
    }
    let mut checked: HashSet<DefId> = HashSet::new();
    // The clauses reported so far: a clause can have several regions, e.g. the argument of `prev`,
    // which is evaluated before the loop and in each iteration, and the copies of a `modifies`
    // target in the closures of a contract.
    let mut reported: HashSet<Span> = HashSet::new();
    let mut stops = Stops { tcx, reported: HashMap::new() };
    for instance in instances {
        let def_id = instance.def.def_id();
        if roots.contains(&tcx.typeck_root_def_id(rustc_internal::internal(tcx, def_id)))
            && checked.insert(def_id)
            && let Some(body) = instance.body()
        {
            check_body(tcx, &body, &mut markers, &mut reported, &mut stops);
        }
    }
}

/// Report every region of `body` whose evaluation can leave it.
fn check_body(
    tcx: TyCtxt,
    body: &Body,
    markers: &mut HashMap<FnDef, Option<Marker>>,
    reported: &mut HashSet<Span>,
    stops: &mut Stops,
) {
    let mut starts = Vec::new();
    let mut ends: HashMap<u64, Vec<BasicBlockIdx>> = HashMap::new();
    for (block, data) in body.blocks.iter().enumerate() {
        let TerminatorKind::Call { func, args, target, .. } = &data.terminator.kind else {
            continue;
        };
        let Ok(func_ty) = func.ty(body.locals()) else { continue };
        let TyKind::RigidTy(RigidTy::FnDef(def, _)) = func_ty.kind() else { continue };
        let marker = *markers.entry(def).or_insert_with(|| match attributes::fn_marker(def) {
            Some(name) if name == START => Some(Marker::Start),
            Some(name) if name == END => Some(Marker::End),
            _ => None,
        });
        let Some(marker) = marker else { continue };
        let Some(Operand::Constant(region)) = args.first() else { continue };
        let Ok(region) = region.const_.eval_target_usize() else { continue };
        match (marker, target) {
            (Marker::Start, Some(target)) => {
                starts.push((block, region, data.terminator.source_info.span, *target))
            }
            (Marker::End, _) => ends.entry(region).or_default().push(block),
            (Marker::Start, None) => {}
        }
    }
    for (start, region, span, first) in starts {
        let ends = ends.get(&region).map(Vec::as_slice).unwrap_or_default();
        if !reported.contains(&span)
            && let Some(exit) = find_exit(body, Some(start), first, ends, stops)
        {
            reported.insert(span);
            report(tcx, body, region, span, exit);
        }
    }
}

/// A path from the start of a region that does not reach its end.
enum Exit {
    /// The blocks of a path that returns from the function, comes back to the start of the region,
    /// or stops at a call that does not return and that Kani does not report, which it does from
    /// the terminator of its last block.
    Leaves(Vec<BasicBlockIdx>),
    /// A block from which a path can run forever without reaching the end.
    Loops(BasicBlockIdx),
}

/// The successors of a terminator other than the cleanup blocks of a panic.
fn successors(kind: &TerminatorKind) -> Vec<BasicBlockIdx> {
    match kind {
        TerminatorKind::Goto { target }
        | TerminatorKind::Drop { target, .. }
        | TerminatorKind::Assert { target, .. } => vec![*target],
        TerminatorKind::SwitchInt { targets, .. } => targets.all_targets(),
        TerminatorKind::Call { target, .. } => target.iter().copied().collect(),
        TerminatorKind::InlineAsm { destination, .. } => destination.iter().copied().collect(),
        TerminatorKind::Resume
        | TerminatorKind::Abort
        | TerminatorKind::Return
        | TerminatorKind::Unreachable => vec![],
    }
}

/// The functions that do not return, by whether Kani reports their calls as failures.
struct Stops<'tcx> {
    tcx: TyCtxt<'tcx>,
    reported: HashMap<Instance, bool>,
}

impl Stops<'_> {
    /// Whether Kani reports a call of `func`, which does not return, as a failure (see the module
    /// documentation).
    fn reports(&mut self, body: &Body, func: &Operand) -> bool {
        let Ok(func_ty) = func.ty(body.locals()) else { return false };
        let TyKind::RigidTy(RigidTy::FnDef(def, args)) = func_ty.kind() else { return false };
        let Ok(instance) = Instance::resolve(def, &args) else { return false };
        if let Some(&reported) = self.reported.get(&instance) {
            return reported;
        }
        // A function that calls itself, directly or not, does not count as reported.
        self.reported.insert(instance, false);
        let marker = attributes::fn_marker(instance.def);
        let reported = instance.kind == InstanceKind::Intrinsic
            || marker.as_deref().and_then(try_get_kani_function)
                == Some(KaniFunction::Hook(KaniHook::Panic))
            || is_panic_function(self.tcx, instance, &instance.name(), marker.as_ref())
            || (!instance.is_foreign_item()
                && instance
                    .body()
                    .is_some_and(|body| find_exit(&body, None, 0, &[], self).is_none()));
        self.reported.insert(instance, reported);
        reported
    }
}

/// Find a path from `first`, the successor of the start `start` of a region, that does not reach
/// one of its ends `ends`. Without a start and ends, find a path from the entry `first` of the body
/// of a function that does not return that does not stop at a call that Kani reports.
fn find_exit(
    body: &Body,
    start: Option<BasicBlockIdx>,
    first: BasicBlockIdx,
    ends: &[BasicBlockIdx],
    stops: &mut Stops,
) -> Option<Exit> {
    let num_blocks = body.blocks.len();
    let is_end = |block: BasicBlockIdx| ends.contains(&block);
    if is_end(first) {
        return None;
    }
    // The blocks that the paths from the start reach before an end (the region), with the block
    // from which a breadth-first search reached each of them first.
    let mut in_region = vec![false; num_blocks];
    let mut parent: Vec<Option<BasicBlockIdx>> = vec![None; num_blocks];
    let path_to = |parent: &[Option<BasicBlockIdx>], mut block: BasicBlockIdx| {
        let mut path = vec![block];
        while let Some(previous) = parent[block] {
            path.push(previous);
            block = previous;
        }
        path.reverse();
        path
    };
    in_region[first] = true;
    let mut queue = VecDeque::from([first]);
    while let Some(block) = queue.pop_front() {
        let kind = &body.blocks[block].terminator.kind;
        let leaves = match kind {
            TerminatorKind::Return => true,
            TerminatorKind::Call { func, target: None, .. } => !stops.reports(body, func),
            _ => false,
        };
        if leaves {
            return Some(Exit::Leaves(path_to(&parent, block)));
        }
        for next in successors(kind) {
            if is_end(next) {
                continue;
            }
            if Some(next) == start {
                return Some(Exit::Leaves(path_to(&parent, block)));
            }
            if !in_region[next] {
                in_region[next] = true;
                parent[next] = Some(block);
                queue.push_back(next);
            }
        }
    }
    // The blocks of the region from which a path reaches an end.
    let mut predecessors: Vec<Vec<BasicBlockIdx>> = vec![vec![]; num_blocks];
    let mut reaches_end = vec![false; num_blocks];
    let mut queue = VecDeque::new();
    for block in (0..num_blocks).filter(|block| in_region[*block]) {
        for next in successors(&body.blocks[block].terminator.kind) {
            if is_end(next) {
                if !reaches_end[block] {
                    reaches_end[block] = true;
                    queue.push_back(block);
                }
            } else {
                predecessors[next].push(block);
            }
        }
    }
    while let Some(block) = queue.pop_front() {
        for &previous in &predecessors[block] {
            if !reaches_end[previous] {
                reaches_end[previous] = true;
                queue.push_back(previous);
            }
        }
    }
    // The other blocks of the region end at a panic, unless they contain a cycle.
    let stuck = |block: BasicBlockIdx| in_region[block] && !reaches_end[block];
    let mut state = vec![0u8; num_blocks]; // 0: not visited, 1: on the stack, 2: done.
    for root in (0..num_blocks).filter(|block| stuck(*block)) {
        if state[root] != 0 {
            continue;
        }
        let mut stack = vec![(root, successors(&body.blocks[root].terminator.kind))];
        state[root] = 1;
        while let Some((block, nexts)) = stack.last_mut() {
            if let Some(next) = nexts.pop() {
                if !stuck(next) {
                    continue;
                }
                match state[next] {
                    0 => {
                        state[next] = 1;
                        let nexts = successors(&body.blocks[next].terminator.kind);
                        stack.push((next, nexts));
                    }
                    1 => return Some(Exit::Loops(next)),
                    _ => {}
                }
            } else {
                state[*block] = 2;
                stack.pop();
            }
        }
    }
    None
}

/// Report the region `region` that starts at `span`, whose evaluation can leave it by `exit`.
fn report(tcx: TyCtxt, body: &Body, region: u64, span: Span, exit: Exit) {
    let clause = match region % CLAUSE_KINDS {
        0 => "this target of a `#[kani::modifies]` clause",
        1 => "this target of a `#[kani::loop_modifies]` clause",
        2 => "this `#[kani::loop_decreases]` clause",
        3 => "this argument of `on_entry` in a `#[kani::loop_invariant]` clause",
        4 => "this argument of `prev` in a `#[kani::loop_invariant]` clause",
        _ => "this `#[kani::loop_invariant]` clause",
    };
    let clause_span = rustc_internal::internal(tcx, span);
    // Whether the terminator of `block` comes from a macro that the clause expands.
    let in_expansion = |block: &BasicBlockIdx| {
        let span = rustc_internal::internal(tcx, body.blocks[*block].terminator.source_info.span);
        span.from_expansion() && clause_span.contains(span.source_callsite())
    };
    // The last block of the path in such a macro, whose terminator leaves the clause.
    let exit_block = match exit {
        Exit::Leaves(path) => path.into_iter().rev().find(in_expansion),
        Exit::Loops(block) => Some(block).filter(in_expansion),
    };
    let mut err = tcx.dcx().struct_span_err(
        clause_span,
        format!(
            "{clause} can leave the code that Kani generates to evaluate it, so the code after \
             it would not be verified on that path"
        ),
    );
    if let Some(block) = exit_block {
        let span = rustc_internal::internal(tcx, body.blocks[block].terminator.source_info.span);
        err = err.with_span_label(span, "the evaluation can leave here");
    }
    err.with_note(
        "this comes from control flow that the clause does not contain itself, such as a `break`, \
         `continue`, `return` or `?` that a macro expands to, or from a call that does not return \
         and that Kani does not report as a failure",
    )
    .emit();
}
