// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
//! The clause effect check: a contract clause or a loop contract expression must not change the
//! memory of the program (<https://github.com/model-checking/kani/issues/3213>).
//!
//! The contract macros evaluate every clause between `enter_contract_clause` and
//! `exit_contract_clause`, which `kani_core` implements, and call `clause_effects_check()` at the
//! end of the clause. This pass instruments the code that runs during these evaluations:
//! - the instructions of each *clause region*, the blocks of a body between the start of an
//!   evaluation and its end;
//! - every body that a clause region can reach in the call graph (the *clause code*).
//!
//! It inserts calls to the functions of `kani_core` that track the effects of an evaluation:
//! - `clause_mark_owned(&raw const x)` after the storage of an address-taken local `x` starts, at
//!   the entry of a function for its address-taken arguments, and on the result of every
//!   allocation: the evaluation created the object;
//! - `clause_write(p)` before every write through a pointer, and before every write to a local of
//!   a clause region that may exist before the region starts;
//! - `clause_dealloc(p)` before every deallocation;
//! - `clause_forbid(msg)` before a call to a foreign function and inline assembly.
//!
//! A write to a local of a function of the clause code, without a dereference, needs no check:
//! a function that runs during an evaluation was called by it, so its frame is newer than the
//! evaluation. All these calls do nothing outside of an evaluation.
//!
//! A clause region without calls (other than the hooks of Kani), without writes through pointers
//! and without writes to locals that may exist before it, cannot change the memory of the
//! program. The pass leaves it alone, and removes its `clause_effects_check()` call, so that a
//! simple clause costs nothing (the *fast path*).
//!
//! For soundness, every MIR construct that writes memory must be classified here. See
//! `docs/src/contract-clause-effects.md` for the assumptions of the check and
//! for what to update on a toolchain upgrade.

use crate::intrinsics::Intrinsic;
use crate::kani_middle::kani_functions::{KaniFunction, KaniHook, KaniIntrinsic, KaniModel};
use crate::kani_middle::reachability::CallGraph;
use crate::kani_middle::rvalue_ty;
use crate::kani_middle::transform::body::{
    InsertPosition, MutableBody, SourceInstruction, synthetic_source_info,
};
use crate::kani_middle::transform::check_values::is_instrumentation_model;
use crate::kani_middle::transform::{BodyTransformation, GlobalPass, TransformationResult};
use crate::kani_queries::QueryDb;
use rustc_middle::ty::TyCtxt;
use rustc_public::mir::mono::{Instance, InstanceKind, MonoItem};
use rustc_public::mir::visit::{Location, PlaceContext};
use rustc_public::mir::{
    BasicBlock, BasicBlockIdx, Body, CastKind, Local, LocalDecl, MirVisitor, Mutability,
    NonDivergingIntrinsic, Operand, Place, ProjectionElem, RawPtrKind, Rvalue, Statement,
    StatementKind, TerminatorKind, WithRetag,
};
use rustc_public::rustc_internal;
use rustc_public::ty::{Abi, ClosureKind, FnDef, GenericArgs, RigidTy, Ty, TyKind};
use rustc_public::{CrateDef, CrateDefType, CrateNum, DefId};
use rustc_span::hygiene::{ExpnKind, MacroKind};
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet, VecDeque};
use tracing::debug;

/// The code that runs while a clause is evaluated, as computed by [`ClauseEffectPass`]: the
/// functions of the clause code, and the clause regions of the other functions. Codegen uses it
/// to report a panic or an assumption during an evaluation as a failure of the clause.
#[derive(Clone, Debug, Default)]
pub struct ClauseCode {
    functions: HashSet<Instance>,
    regions: HashMap<Instance, HashSet<BasicBlockIdx>>,
    unbracketed: HashMap<Instance, HashSet<BasicBlockIdx>>,
    /// The symbols that the Rust functions of the local crate define (see
    /// [`ClauseEffectPass::extern_fns`]).
    defined_symbols: HashSet<String>,
}

impl ClauseCode {
    /// Whether the block `bb` of `instance` may run while a clause is evaluated.
    pub fn contains(&self, instance: Instance, bb: BasicBlockIdx) -> bool {
        self.functions.contains(&instance)
            || self.regions.get(&instance).is_some_and(|blocks| blocks.contains(&bb))
            || self.always_contains(instance, bb)
    }

    /// Whether the block `bb` of `instance` only runs while a clause is evaluated, without the
    /// calls that track the depth of evaluation: the fast path removed them.
    pub fn always_contains(&self, instance: Instance, bb: BasicBlockIdx) -> bool {
        self.unbracketed.get(&instance).is_some_and(|blocks| blocks.contains(&bb))
    }

    /// Whether a Rust function of the local crate defines `symbol` (`#[no_mangle]`,
    /// `#[export_name]`): a foreign declaration that links to it runs that body, which is clause
    /// code when a clause calls it through a function pointer.
    pub fn defines_symbol(&self, symbol: &str) -> bool {
        self.defined_symbols.contains(symbol)
    }
}

#[derive(Debug, Clone)]
pub struct ClauseEffectPass {
    kani_functions: HashMap<KaniFunction, FnDef>,
    kani: KaniLibrary,
    /// The functions of the local crate that give their symbol (`#[no_mangle]`,
    /// `#[export_name]`), with the symbol, computed on the first run.
    extern_fns: OnceCell<Vec<(Instance, String)>>,
}

impl ClauseEffectPass {
    pub fn new(queries: &QueryDb) -> Self {
        let kani_functions = queries.kani_functions().clone();
        ClauseEffectPass {
            kani: KaniLibrary::new(&kani_functions),
            kani_functions,
            extern_fns: OnceCell::new(),
        }
    }

    /// The non-generic functions of the local crate that give their symbol (`#[no_mangle]`,
    /// `#[export_name]`), with that symbol. A foreign declaration that links to the symbol runs
    /// the Rust body, also through a function pointer of any ABI.
    fn extern_fns(&self, tcx: TyCtxt) -> &[(Instance, String)] {
        self.extern_fns.get_or_init(|| {
            rustc_public::all_local_items()
                .into_iter()
                .filter(|item| matches!(item.kind(), rustc_public::ItemKind::Fn))
                .filter_map(|item| Instance::try_from(item).ok())
                .filter(|instance| {
                    let def_id = rustc_internal::internal(tcx, instance.def.def_id());
                    tcx.codegen_fn_attrs(def_id).contains_extern_indicator()
                })
                .map(|instance| (instance, instance.mangled_name()))
                .collect()
        })
    }

    /// Whether a function of the local crate defines `symbol` (see [`Self::extern_fns`]).
    fn defines_symbol(&self, symbol: &str) -> bool {
        self.extern_fns.get().is_some_and(|fns| fns.iter().any(|(_, s)| s == symbol))
    }

    fn function(&self, function: impl Into<KaniFunction>) -> Instance {
        let def = self.kani_functions[&function.into()];
        Instance::resolve(def, &GenericArgs(vec![])).unwrap()
    }

    /// Whether a harness that reaches `instances` may evaluate a clause. Every clause evaluation
    /// calls `enter_contract_clause`, also through the clause guard, so the harness evaluates no
    /// clause if it does not reach that function. The exception is a body with clause regions
    /// that an earlier harness of the codegen unit analyzed: the fast path may have removed the
    /// bracket of its regions, and codegen still needs to know about them.
    fn may_evaluate_clauses(
        &self,
        instances: &[Instance],
        transformer: &BodyTransformation,
    ) -> bool {
        let enter = self.kani_functions.get(&KaniModel::EnterContractClause.into());
        instances.iter().any(|instance| {
            enter.is_some_and(|enter| instance.def.def_id() == enter.def_id())
                || transformer.clause_state.roots.contains_key(instance)
        })
    }
}

impl GlobalPass for ClauseEffectPass {
    /// The pass does not depend on `-Z function-contracts` or `-Z loop-contracts`, since Kani
    /// evaluates clauses without these options too: by default, it asserts the contracts of the
    /// functions that a harness calls, and the loop contract macros evaluate the expressions of
    /// `on_entry`, `prev`, `loop_modifies` and `loop_decreases` in the function that contains
    /// the loop. A harness that evaluates no clause costs nothing (see [`Self::transform`]).
    fn is_enabled(&self, _query_db: &QueryDb) -> bool {
        true
    }

    fn transform(
        &mut self,
        tcx: TyCtxt,
        call_graph: &CallGraph,
        _starting_items: &[MonoItem],
        instances: Vec<Instance>,
        transformer: &mut BodyTransformation,
    ) -> bool {
        if !self.may_evaluate_clauses(&instances, transformer) {
            transformer.clause_code = ClauseCode::default();
            return false;
        }
        // The harnesses of a codegen unit share the body cache, and this pass runs for each of
        // them: process each body once, and keep what the next harnesses need.
        let mut modified = false;
        let extern_fns: Vec<Instance> =
            self.extern_fns(tcx).iter().map(|(instance, _)| *instance).collect();

        // 1. Find the clause regions of the bodies that this harness reaches for the first
        //    time. The check of a trivial region cannot fail: remove it.
        for instance in &instances {
            // `enter_contract_clause_guard` starts the evaluation of its caller.
            if !instance.has_body()
                || skip_body(&self.kani, *instance)
                || is_enter_guard(&self.kani, *instance)
                || transformer.clause_state.analyzed.contains(instance)
            {
                continue;
            }
            transformer.clause_state.analyzed.insert(*instance);
            // Most bodies have no clause region: look for one without copying the body.
            let regions = find_regions(&self.kani, transformer.body_ref(tcx, *instance));
            if regions.is_empty() {
                continue;
            }
            let mut body = transformer.body(tcx, *instance);
            let saved = saved_values(tcx, &body);
            let mut removed = leak_saved_values(&mut body, &saved);
            for region in &regions {
                reject_early_exit(tcx, &body, region);
            }
            let mut root = RootInfo::default();
            let mut unbracket = vec![];
            for region in &regions {
                if let Some(closures) = self.trivial_region(tcx, &body, region, transformer) {
                    for bb in &region.checks {
                        removed |= remove_check(&mut body, *bb);
                    }
                    // A trivial evaluation needs no state: remove its bracket too, so that the
                    // code is the same as without the check. The calls would also make the loop
                    // assigns inference of CBMC imprecise in the body of a loop. Codegen still
                    // reports a panic in the region as a failure of the clause.
                    if closures.is_empty()
                        && let Some(exit) = bracket_exit(&self.kani, &body, region)
                    {
                        unbracket.push((region.enter, exit));
                        root.unbracketed.extend(region.blocks.iter().copied());
                    }
                    for closure in closures {
                        let mut closure_body = transformer.body(tcx, closure);
                        let mut changed = false;
                        for bb in find_check_calls(&self.kani, &closure_body) {
                            changed |= remove_check(&mut closure_body, bb);
                        }
                        if changed {
                            update(transformer, closure, closure_body);
                        }
                        // The closure runs only in the evaluation of the region.
                        transformer.clause_state.region_functions.insert(closure);
                    }
                } else {
                    let (callees, indirect) = region_callees(&body, region);
                    root.seeds.extend(callees);
                    root.indirect |= indirect;
                    let starts = fresh_locals(&body, &region.blocks, &saved);
                    for bb in &region.blocks {
                        // A block in two regions: a local is fresh only if both regions start it.
                        root.fresh
                            .entry(*bb)
                            .and_modify(|locals| locals.retain(|local| starts.contains(local)))
                            .or_insert_with(|| starts.clone());
                    }
                }
            }
            for (enter, exit) in unbracket {
                remove_call(&mut body, enter);
                remove_call(&mut body, exit);
            }
            if removed {
                modified = true;
                update(transformer, *instance, body);
            }
            transformer.clause_state.roots.insert(*instance, root);
        }

        // 2. The clause code: what the regions of this harness reach in the call graph.
        let mut seeds = vec![];
        let mut indirect = false;
        for instance in &instances {
            if let Some(root) = transformer.clause_state.roots.get(instance) {
                seeds.extend(root.seeds.iter().copied());
                indirect |= root.indirect;
            }
        }
        let functions =
            clause_code(tcx, &self.kani, call_graph, seeds, indirect, &extern_fns, transformer);
        debug!(functions = ?functions.iter().map(|function| function.name()).collect::<Vec<_>>(), "clause_effects");

        // The code of the quantifier predicates of the clause code.
        let quantified = quantified_code(&self.kani, call_graph, &functions);

        // 3. Instrument the clause code wholly, and the other bodies with clause regions only in
        //    their non-trivial regions: the rest of such a body runs outside of evaluations.
        //    A later harness of the codegen unit may reach a body from a clause: then instrument
        //    the blocks that are left.
        for instance in instances.iter().copied() {
            let whole = functions.contains(&instance);
            if !instance.has_body()
                || skip_body(&self.kani, instance)
                || !(whole || transformer.clause_state.roots.contains_key(&instance))
            {
                continue;
            }
            let done = match transformer.clause_state.instrumented.get(&instance) {
                Some(Instrumented::Whole) => continue,
                Some(Instrumented::Regions(_)) if !whole => continue,
                Some(Instrumented::Regions(done)) => done.clone(),
                None => HashSet::new(),
            };
            let fresh = transformer
                .clause_state
                .roots
                .get(&instance)
                .map(|root| root.fresh.clone())
                .unwrap_or_default();
            debug!(instance = instance.name(), whole, ?fresh, "clause_effects instrument");
            let unbracketed = transformer
                .clause_state
                .roots
                .get(&instance)
                .map(|root| root.unbracketed.clone())
                .unwrap_or_default();
            let mut body = MutableBody::from(transformer.body(tcx, instance));
            let len = body.blocks().len();
            // The blocks of a region without bracket are trivial: they need no instrumentation,
            // and they keep their indices for codegen.
            let blocks: Vec<BasicBlockIdx> = (0..len)
                .filter(|bb| {
                    !done.contains(bb)
                        && !unbracketed.contains(bb)
                        && (whole || fresh.contains_key(bb))
                })
                .collect();
            let quantified = quantified.contains(&instance);
            let changed = self.instrument(tcx, &mut body, &blocks, &fresh, whole, quantified);
            // The instrumentation appends the blocks that it splits off.
            let state = if whole {
                Instrumented::Whole
            } else {
                Instrumented::Regions(blocks.into_iter().chain(len..body.blocks().len()).collect())
            };
            transformer.clause_state.instrumented.insert(instance, state);
            if changed {
                modified = true;
                update(transformer, instance, body.into());
            }
            if transformer.clause_state.roots.contains_key(&instance) {
                // The instrumentation splits blocks: find the regions again.
                let body = transformer.body(tcx, instance);
                let blocks = find_regions(&self.kani, &body)
                    .iter()
                    .flat_map(|region| region.blocks.clone())
                    .collect();
                transformer.clause_state.roots.get_mut(&instance).unwrap().blocks = blocks;
            }
        }

        // 4. Tell codegen which code runs in a clause evaluation.
        let roots: Vec<_> = instances
            .iter()
            .filter_map(|instance| Some((*instance, transformer.clause_state.roots.get(instance)?)))
            .collect();
        let regions =
            roots.iter().map(|(instance, root)| (*instance, root.blocks.clone())).collect();
        let unbracketed =
            roots.iter().map(|(instance, root)| (*instance, root.unbracketed.clone())).collect();
        let mut functions = functions;
        functions.extend(transformer.clause_state.region_functions.iter().copied());
        let defined_symbols =
            self.extern_fns(tcx).iter().map(|(_, symbol)| symbol.clone()).collect();
        transformer.clause_code = ClauseCode { functions, regions, unbracketed, defined_symbols };
        modified
    }
}

/// What [`ClauseEffectPass`] keeps for the next harnesses of a codegen unit.
#[derive(Clone, Debug, Default)]
pub struct ClauseState {
    /// The bodies that the pass looked for clause regions in.
    analyzed: HashSet<Instance>,
    /// The bodies with clause regions.
    roots: HashMap<Instance, RootInfo>,
    /// The bodies that the pass instrumented, and how.
    instrumented: HashMap<Instance, Instrumented>,
    /// The closures that only run in the evaluation of a trivial region.
    region_functions: HashSet<Instance>,
}

/// The blocks of a body that [`ClauseEffectPass`] instrumented.
#[derive(Clone, Debug)]
enum Instrumented {
    /// All of them: the body is clause code.
    Whole,
    /// The blocks of its non-trivial clause regions, with the blocks that the instrumentation
    /// split off them.
    Regions(HashSet<BasicBlockIdx>),
}

/// The clause regions of a body.
#[derive(Clone, Debug, Default)]
struct RootInfo {
    /// The functions that the non-trivial regions call or drop directly.
    seeds: Vec<Instance>,
    /// Whether a non-trivial region makes an indirect call.
    indirect: bool,
    /// The blocks of the non-trivial regions, with the locals that the evaluation creates.
    fresh: HashMap<BasicBlockIdx, HashSet<Local>>,
    /// The blocks of all regions, once the body is instrumented.
    blocks: HashSet<BasicBlockIdx>,
    /// The blocks of the trivial regions whose bracket the fast path removed. They only run in
    /// the evaluation of their clause.
    unbracketed: HashSet<BasicBlockIdx>,
}

/// Replace the cached body of `instance`, which must be cached already.
fn update(transformer: &mut BodyTransformation, instance: Instance, body: Body) {
    transformer.cache.entry(instance).and_modify(|result| {
        *result = TransformationResult(body, true);
    });
}

/// The blocks of a body that run during one clause evaluation, from the call that starts it to
/// the call that checks it, or to its end.
#[derive(Debug)]
struct Region {
    /// The block whose terminator starts the evaluation.
    enter: BasicBlockIdx,
    /// A block of the region that leaves the evaluation without ending it: a `Return`, or the
    /// block that starts the evaluation again (a jump back before the clause).
    exit: Option<BasicBlockIdx>,
    /// Whether the region reaches a block with other nested evaluations open than before: the
    /// code left one of them before its end (see [`region_from`]).
    unmatched: bool,
    /// Whether the evaluation uses a clause guard, which ends it when it is dropped.
    guarded: bool,
    blocks: Vec<BasicBlockIdx>,
    /// The blocks whose terminator is a call to `clause_effects_check()`.
    checks: Vec<BasicBlockIdx>,
}

/// What a call does for the clause effect check.
enum Callee {
    /// A call to a function with a known instance.
    Direct(Instance),
    /// A call through a function pointer or a trait object.
    Indirect,
}

fn callee(func: &Operand, locals: &[LocalDecl]) -> Callee {
    let ty = func.ty(locals).unwrap();
    match ty.kind() {
        TyKind::RigidTy(RigidTy::FnDef(def, args)) => match Instance::resolve(def, &args) {
            Ok(instance) if !matches!(instance.kind, InstanceKind::Virtual { .. }) => {
                Callee::Direct(instance)
            }
            _ => Callee::Indirect,
        },
        _ => Callee::Indirect,
    }
}

/// The drop glue that a `Drop` terminator runs. Dropping a trait object calls the destructor of
/// its vtable, an indirect call.
fn drop_callee(place: &Place, locals: &[LocalDecl]) -> Callee {
    match place.ty(locals) {
        Ok(ty) => {
            let instance = Instance::resolve_drop_in_place(ty);
            if matches!(instance.kind, InstanceKind::Virtual { .. })
                || matches!(ty.kind(), TyKind::RigidTy(RigidTy::Dynamic(..)))
            {
                Callee::Indirect
            } else {
                Callee::Direct(instance)
            }
        }
        Err(_) => Callee::Indirect,
    }
}

/// The functions of the Kani library. The pass recognizes them by their definition, as codegen
/// does for the hooks (see `GotocHooks::hook_applies`), and not by their `kanitool::fn_marker`
/// attribute or their path, which a function of user code can also have: such a function is an
/// ordinary function, whose body the pass must instrument.
#[derive(Clone, Debug)]
struct KaniLibrary {
    functions: HashMap<DefId, KaniFunction>,
    /// The crate of the Kani library: `kani`, or `core` when Kani verifies the standard library.
    krate: Option<CrateNum>,
}

impl KaniLibrary {
    fn new(kani_functions: &HashMap<KaniFunction, FnDef>) -> Self {
        let functions = kani_functions.iter().map(|(function, def)| (def.def_id(), *function));
        let krate = kani_functions.values().next().map(|def| def.krate().id);
        let functions = functions.collect();
        KaniLibrary { functions, krate }
    }

    /// The Kani function that `instance` is an instance of, if any.
    fn function(&self, instance: Instance) -> Option<KaniFunction> {
        self.functions.get(&instance.def.def_id()).copied()
    }

    fn is(&self, instance: Instance, function: impl Into<KaniFunction>) -> bool {
        self.function(instance) == Some(function.into())
    }

    /// Whether `instance` is defined in the crate of the Kani library.
    fn defines(&self, instance: Instance) -> bool {
        self.krate == Some(instance.def.krate().id)
    }
}

/// Whether `instance` is `kani::internal::enter_contract_clause_guard`, which the contract macros
/// call to start a clause evaluation.
fn is_enter_guard(kani: &KaniLibrary, instance: Instance) -> bool {
    kani.defines(instance) && instance.def.name().ends_with("internal::enter_contract_clause_guard")
}

/// Whether `instance` is `kani::internal::apply_closure`, which evaluates a postcondition.
fn is_apply_closure(kani: &KaniLibrary, instance: Instance) -> bool {
    kani.defines(instance) && instance.def.name().ends_with("internal::apply_closure")
}

/// The clause regions of `body`.
fn find_regions(kani: &KaniLibrary, body: &Body) -> Vec<Region> {
    let locals = body.locals();
    let mut regions = vec![];
    for (enter, block) in body.blocks.iter().enumerate() {
        let TerminatorKind::Call { func, destination, target: Some(target), .. } =
            &block.terminator.kind
        else {
            continue;
        };
        let Some(guard) = bracket_start(kani, func, destination, locals) else { continue };
        regions.push(region_from(kani, body, enter, *target, guard));
    }
    regions
}

/// If the call of `func` with `destination` starts a clause evaluation, the guard of the
/// evaluation, if it has one.
fn bracket_start(
    kani: &KaniLibrary,
    func: &Operand,
    destination: &Place,
    locals: &[LocalDecl],
) -> Option<Option<Local>> {
    match callee(func, locals) {
        Callee::Direct(instance) if is_enter_guard(kani, instance) => Some(Some(destination.local)),
        Callee::Direct(instance) if kani.is(instance, KaniModel::EnterContractClause) => Some(None),
        _ => None,
    }
}

/// The region of the evaluation that the call in `enter` starts, which continues in `start`.
///
/// The evaluation may start other evaluations inline before its end, which nest in it: e.g. the
/// `loop_decreases` or `on_entry` of a loop with a loop contract in a `requires` clause, which
/// the loop contract macros evaluate in the body that contains the loop. Their code is part of
/// this evaluation, so the traversal goes through them: it keeps the nested evaluations that are
/// open, innermost last, with their guard if they have one, and only the end of this evaluation
/// ends the region. Nested evaluations through calls are in other bodies.
fn region_from(
    kani: &KaniLibrary,
    body: &Body,
    enter: BasicBlockIdx,
    start: BasicBlockIdx,
    guard: Option<Local>,
) -> Region {
    let locals = body.locals();
    let mut blocks = vec![];
    let mut checks = vec![];
    let mut exit = None;
    let mut unmatched = false;
    let mut visited: HashMap<BasicBlockIdx, Vec<Option<Local>>> = HashMap::new();
    let mut queue = VecDeque::from([(start, vec![])]);
    while let Some((bb, mut nested)) = queue.pop_front() {
        if let Some(seen) = visited.get(&bb) {
            // Evaluations nest like the code that the macros generate: a block reached with
            // other open evaluations was reached by leaving one of them before its end.
            if *seen != nested {
                unmatched = true;
                exit.get_or_insert(bb);
            }
            continue;
        }
        visited.insert(bb, nested.clone());
        blocks.push(bb);
        // A `Return`, or the block that starts this evaluation: the evaluation was left (e.g. by
        // a `break` to an outer loop).
        if bb == enter {
            exit.get_or_insert(bb);
            continue;
        }
        let block = &body.blocks[bb];
        if matches!(block.terminator.kind, TerminatorKind::Return) {
            exit.get_or_insert(bb);
        }
        // `guard.done = true` follows the end of an evaluation with a guard. It ends it also when
        // the fast path removed the check.
        let current = nested.last().copied().unwrap_or(guard);
        let done = current.is_some_and(|guard| {
            block.statements.iter().any(|stmt| {
                matches!(&stmt.kind, StatementKind::Assign(place, _)
                    if place.local == guard && !place.projection.is_empty())
            })
        });
        if done && nested.pop().is_none() {
            continue;
        }
        let current = nested.last().copied().unwrap_or(guard);
        // Whether the terminator ends the innermost open evaluation.
        let end = match &block.terminator.kind {
            TerminatorKind::Drop { place, .. } => {
                current.is_some_and(|guard| place.local == guard && place.projection.is_empty())
            }
            TerminatorKind::Call { func, destination, .. } => {
                if let Some(nested_guard) = bracket_start(kani, func, destination, locals) {
                    nested.push(nested_guard);
                    false
                } else {
                    match callee(func, locals) {
                        // The check of a nested evaluation does not end it, its exit does.
                        Callee::Direct(instance)
                            if kani.is(instance, KaniHook::ClauseEffectsCheck) =>
                        {
                            if nested.is_empty() {
                                checks.push(bb);
                            }
                            nested.is_empty()
                        }
                        Callee::Direct(instance) => {
                            kani.is(instance, KaniModel::ExitContractClause)
                                && nested.last().is_none_or(|nested_guard| nested_guard.is_none())
                        }
                        Callee::Indirect => false,
                    }
                }
            }
            _ => false,
        };
        if end && nested.pop().is_none() {
            continue;
        }
        queue.extend(block.terminator.successors().into_iter().map(|bb| (bb, nested.clone())));
    }
    blocks.sort();
    Region { enter, exit, unmatched, guarded: guard.is_some(), blocks, checks }
}

/// Whether the terminator of `block` calls `enter_contract_clause` or `exit_contract_clause`.
fn calls_bracket(kani: &KaniLibrary, block: &BasicBlock, locals: &[LocalDecl]) -> bool {
    matches!(&block.terminator.kind, TerminatorKind::Call { func, .. }
        if matches!(callee(func, locals), Callee::Direct(instance)
            if kani.is(instance, KaniModel::EnterContractClause)
                || kani.is(instance, KaniModel::ExitContractClause)))
}

/// The block whose terminator calls `exit_contract_clause` right after the trivial region
/// `region`, whose check the fast path removed, if the region is a bracket of the loop contract
/// macros (`enter_contract_clause()`, the clause, `clause_effects_check()`,
/// `exit_contract_clause()`) that contains no other bracket.
fn bracket_exit(kani: &KaniLibrary, body: &Body, region: &Region) -> Option<BasicBlockIdx> {
    let locals = body.locals();
    if region.guarded
        || region.checks.len() != 1
        || region.blocks.iter().any(|bb| calls_bracket(kani, &body.blocks[*bb], locals))
    {
        return None;
    }
    let TerminatorKind::Goto { mut target } = body.blocks[region.checks[0]].terminator.kind else {
        return None;
    };
    // The temporaries of the clause die between the check and the exit.
    for _ in 0..4 {
        let block = &body.blocks[target];
        if region.blocks.contains(&target) {
            return None;
        }
        match &block.terminator.kind {
            TerminatorKind::Call { func, .. } => {
                return matches!(callee(func, locals), Callee::Direct(instance)
                    if kani.is(instance, KaniModel::ExitContractClause))
                .then_some(target);
            }
            TerminatorKind::Goto { target: next } => target = *next,
            _ => return None,
        }
    }
    None
}

/// Replace the call that terminates `bb` by a jump to its target.
fn remove_call(body: &mut Body, bb: BasicBlockIdx) {
    let terminator = &mut body.blocks[bb].terminator;
    if let TerminatorKind::Call { target: Some(target), .. } = terminator.kind {
        terminator.kind = TerminatorKind::Goto { target };
    }
}

/// The blocks of `body` whose terminator calls `clause_effects_check()`.
fn find_check_calls(kani: &KaniLibrary, body: &Body) -> Vec<BasicBlockIdx> {
    body.blocks
        .iter()
        .enumerate()
        .filter_map(|(bb, block)| match &block.terminator.kind {
            TerminatorKind::Call { func, .. } => match callee(func, body.locals()) {
                Callee::Direct(instance) if kani.is(instance, KaniHook::ClauseEffectsCheck) => {
                    Some(bb)
                }
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// Replace the call `destination = clause_effects_check(value)` that terminates `bb` by the
/// assignment `destination = value` and a jump to its target.
fn remove_check(body: &mut Body, bb: BasicBlockIdx) -> bool {
    let block = &mut body.blocks[bb];
    let TerminatorKind::Call { args, destination, target: Some(target), .. } =
        &block.terminator.kind
    else {
        return false;
    };
    let assign = Statement {
        kind: StatementKind::Assign(
            destination.clone(),
            Rvalue::Use(args[0].clone(), WithRetag::No),
        ),
        source_info: block.terminator.source_info.clone(),
    };
    let target = *target;
    block.statements.push(assign);
    block.terminator.kind = TerminatorKind::Goto { target };
    true
}

/// The functions that the calls and drops of a region reach directly, and whether the region
/// makes an indirect call.
fn region_callees(body: &Body, region: &Region) -> (Vec<Instance>, bool) {
    let locals = body.locals();
    let mut callees = vec![];
    let mut indirect = false;
    for bb in &region.blocks {
        match &body.blocks[*bb].terminator.kind {
            TerminatorKind::Call { func, .. } => match callee(func, locals) {
                Callee::Direct(instance) => callees.push(instance),
                Callee::Indirect => indirect = true,
            },
            TerminatorKind::Drop { place, .. } => match drop_callee(place, locals) {
                Callee::Direct(instance) => callees.push(instance),
                Callee::Indirect => indirect = true,
            },
            TerminatorKind::Goto { .. }
            | TerminatorKind::SwitchInt { .. }
            | TerminatorKind::Resume
            | TerminatorKind::Abort
            | TerminatorKind::Return
            | TerminatorKind::Unreachable
            | TerminatorKind::Assert { .. }
            | TerminatorKind::InlineAsm { .. } => {}
        }
    }
    (callees, indirect)
}

/// The functions that the clause regions reach: the `seeds`, and every function that a function
/// of the result reaches in the call graph. If any of them calls through a function pointer or a
/// trait object, the result also includes every function that some code can call indirectly.
fn clause_code(
    tcx: TyCtxt,
    kani: &KaniLibrary,
    call_graph: &CallGraph,
    seeds: Vec<Instance>,
    mut indirect: bool,
    extern_fns: &[Instance],
    transformer: &mut BodyTransformation,
) -> HashSet<Instance> {
    let mut functions = HashSet::new();
    let mut queue: VecDeque<Instance> = seeds.into();
    let mut added_indirect = false;
    loop {
        while let Some(instance) = queue.pop_front() {
            if !functions.insert(instance) {
                continue;
            }
            queue.extend(call_graph.successors(&MonoItem::Fn(instance)).filter_map(
                |item| match item {
                    MonoItem::Fn(instance) => Some(*instance),
                    MonoItem::Static(_) | MonoItem::GlobalAsm(_) => None,
                },
            ));
            if !indirect && instance.has_body() && !skip_body(kani, instance) {
                let body = transformer.body_ref(tcx, instance);
                indirect = body.blocks.iter().any(|block| match &block.terminator.kind {
                    TerminatorKind::Call { func, .. } => {
                        matches!(callee(func, body.locals()), Callee::Indirect)
                    }
                    TerminatorKind::Drop { place, .. } => {
                        matches!(drop_callee(place, body.locals()), Callee::Indirect)
                    }
                    _ => false,
                });
            }
        }
        if indirect && !added_indirect {
            added_indirect = true;
            queue.extend(call_graph.indirect_targets().filter_map(|item| match item {
                MonoItem::Fn(instance) => Some(*instance),
                MonoItem::Static(_) | MonoItem::GlobalAsm(_) => None,
            }));
            // A function pointer to a foreign declaration, of any ABI, runs the Rust function
            // that defines its symbol, if any. Foreign items are not nodes of the call graph.
            queue.extend(extern_fns.iter().copied());
        } else {
            break;
        }
    }
    functions
}

/// The functions that the predicates of the quantifiers in `functions` reach in the call graph.
fn quantified_code(
    kani: &KaniLibrary,
    call_graph: &CallGraph,
    functions: &HashSet<Instance>,
) -> HashSet<Instance> {
    let mut queue: VecDeque<Instance> = functions
        .iter()
        .filter(|instance| {
            kani.is(**instance, KaniHook::Forall) || kani.is(**instance, KaniHook::Exists)
        })
        .filter_map(|instance| quantifier_predicate(*instance))
        .collect();
    let mut quantified = HashSet::new();
    while let Some(instance) = queue.pop_front() {
        if quantified.insert(instance) {
            queue.extend(call_graph.successors(&MonoItem::Fn(instance)).filter_map(
                |item| match item {
                    MonoItem::Fn(instance) => Some(*instance),
                    MonoItem::Static(_) | MonoItem::GlobalAsm(_) => None,
                },
            ));
        }
    }
    quantified
}

/// The predicate of the quantifier hook `instance`, the closure in its generic arguments (see
/// `handle_quantifier` in codegen).
fn quantifier_predicate(instance: Instance) -> Option<Instance> {
    instance.args().0.iter().find_map(|arg| match arg.ty()?.kind().rigid()? {
        RigidTy::Closure(def, args) => Instance::resolve_closure(*def, args, ClosureKind::Fn).ok(),
        _ => None,
    })
}

/// Whether the pass must leave the body of `instance` alone: the functions of Kani that keep the
/// state of the verification, whose writes are not effects of the program. Every other body is
/// instrumented, including the functions of Kani that change the memory of the program, such as
/// the havoc of the `modifies` targets of a contract replacement (`write_any`). A function of
/// another crate with the marker or the path of such a function is instrumented (see
/// [`KaniLibrary`]).
fn skip_body(kani: &KaniLibrary, instance: Instance) -> bool {
    if kani.defines(instance) && is_instrumentation_model(instance) {
        return true;
    }
    match kani.function(instance) {
        None => false,
        // Codegen generates the code of a hook.
        Some(KaniFunction::Hook(_)) => true,
        Some(KaniFunction::Intrinsic(intrinsic)) => match intrinsic {
            KaniIntrinsic::AnyModifies
            | KaniIntrinsic::CheckedAlignOf
            | KaniIntrinsic::CheckedSizeOf
            | KaniIntrinsic::AutomaticHarness
            | KaniIntrinsic::ValidValue
            | KaniIntrinsic::WriteAny => false,
            KaniIntrinsic::IsInitialized => true,
        },
        Some(KaniFunction::Model(model)) => match model {
            // The state of contracts and of the clause effect check.
            KaniModel::ClauseMarkOwned
            | KaniModel::ClauseWrite
            | KaniModel::ContractCheckMode
            | KaniModel::EndContractCheck
            | KaniModel::EnterContractClause
            | KaniModel::ExitContractClause
            | KaniModel::InContractClause
            | KaniModel::SetPanicsOnlyIf
            | KaniModel::SetPanicsIf
            | KaniModel::RestorePanicPermission
            | KaniModel::RunContract
            | KaniModel::RunContractCheck
            | KaniModel::RunLoopContract => true,
            // The state of the memory initialization and validity checks.
            KaniModel::CopyInitState
            | KaniModel::CopyInitStateSingle
            | KaniModel::CopyInitStateMasked
            | KaniModel::LoadArgument
            | KaniModel::StoreArgument
            | KaniModel::InitializeMemoryInitializationState
            | KaniModel::InitializeUntypedWriteState
            | KaniModel::IsPtrInitialized
            | KaniModel::IsStrPtrInitialized
            | KaniModel::IsUntypedWrite
            | KaniModel::IsSliceChunkPtrInitialized
            | KaniModel::IsSlicePtrInitialized
            | KaniModel::SetPtrInitialized
            | KaniModel::SetSliceChunkPtrInitialized
            | KaniModel::SetSlicePtrInitialized
            | KaniModel::SetPtrInitializedKeep
            | KaniModel::SetSliceChunkPtrInitializedKeep
            | KaniModel::SetSlicePtrInitializedKeep
            | KaniModel::SetStrPtrInitialized
            | KaniModel::SetUntypedWrite => true,
            // Models of program behavior.
            KaniModel::AlignOfDynObject
            | KaniModel::NondetFn0
            | KaniModel::NondetFn1
            | KaniModel::NondetFn1Ref
            | KaniModel::NondetFn2
            | KaniModel::NondetFn2RefRef
            | KaniModel::NondetFn2RefVal
            | KaniModel::NondetFn2ValRef
            | KaniModel::NondetFn3
            | KaniModel::AlignOfVal
            | KaniModel::AnySliceMutUnbounded
            | KaniModel::AnySliceRefUnbounded
            | KaniModel::AnyVecUnbounded
            | KaniModel::Any
            | KaniModel::AnyArc
            | KaniModel::AnyBox
            | KaniModel::AnyByteStrRef
            | KaniModel::AnyCStrRef
            | KaniModel::AnyCharArrayRefSearcher
            | KaniModel::AnyCharArraySearcher
            | KaniModel::DebugCLikeEnumWriteStr
            | KaniModel::DebugStructFieldsFinish
            | KaniModel::AnyCharSliceSearcher
            | KaniModel::AnyFormatter
            | KaniModel::AnyPtr
            | KaniModel::AnyRc
            | KaniModel::AnySliceRef
            | KaniModel::AnyStrRef
            | KaniModel::AnyWtf8Ref
            | KaniModel::AssumeSafe
            | KaniModel::BoundedAny
            | KaniModel::CheckBinaryFmt
            | KaniModel::CheckDebugFmt
            | KaniModel::CheckDisplayFmt
            | KaniModel::CheckLowerExpFmt
            | KaniModel::CheckLowerHexFmt
            | KaniModel::CheckOctalFmt
            | KaniModel::CheckPointerFmt
            | KaniModel::CheckUpperExpFmt
            | KaniModel::CheckUpperHexFmt
            | KaniModel::Offset
            | KaniModel::PtrOffsetFrom
            | KaniModel::PtrOffsetFromUnsigned
            | KaniModel::PanicStub
            | KaniModel::SizeOfDynObject
            | KaniModel::SizeOfSliceObject
            | KaniModel::SizeOfVal
            // Unlike `RunLoopContract` (whose body is copied into a user-crate register function),
            // these models are called directly as the clause wrappers of callee loop contracts and
            // must be analyzed by `ClauseEffectPass` so their closures are checked for effects.
            | KaniModel::RunCalleeLoopContract0
            | KaniModel::RunCalleeLoopContract1
            | KaniModel::RunCalleeLoopContract2
            | KaniModel::WriteAnySlice
            | KaniModel::WriteAnySlim
            | KaniModel::WriteAnyStr => false,
        },
    }
}

impl ClauseEffectPass {
    /// If the clause region is trivial, the closures whose `clause_effects_check()` calls the
    /// fast path removes: those that the region calls through `apply_closure` or `Fn::call`.
    ///
    /// A region is trivial if the code it runs, looking through these calls, only calls the
    /// hooks of Kani and functions with an empty body, writes no memory through a pointer,
    /// writes no local that may exist before it, and drops nothing with drop glue. Such a region
    /// cannot change the memory of the program. This is a syntactic check of the bodies, not an
    /// analysis.
    fn trivial_region(
        &self,
        tcx: TyCtxt,
        body: &Body,
        region: &Region,
        transformer: &mut BodyTransformation,
    ) -> Option<Vec<Instance>> {
        let fresh = fresh_locals(body, &region.blocks, &saved_values(tcx, body));
        let mut closures = vec![];
        trivial_blocks(
            tcx,
            &self.kani,
            body,
            &region.blocks,
            Some(&fresh),
            transformer,
            &mut closures,
            0,
        )
        .then_some(closures)
    }

    /// Insert the instrumentation of the clause effect check in `blocks`, with the stricter rule
    /// for the writes to locals in the blocks of the clause regions `fresh`, which lists the
    /// locals that each region creates. With `entry`, also mark the address-taken locals that
    /// exist at the entry of the function, as the evaluation that calls it creates them. Returns
    /// whether it changed the body.
    ///
    /// Codegen inlines the code of a quantifier predicate into the quantified expression, which
    /// cannot contain the calls of the instrumentation. In such code (`quantified`), the pass
    /// inserts nothing: it reports an effect as a compile error, and omits the marks of the
    /// objects that the evaluation creates, which only matter for the effects.
    fn instrument(
        &self,
        tcx: TyCtxt,
        body: &mut MutableBody,
        blocks: &[BasicBlockIdx],
        fresh: &HashMap<BasicBlockIdx, HashSet<Local>>,
        entry: bool,
        quantified: bool,
    ) -> bool {
        let address_taken = address_taken_locals(body);
        let mut changed = false;
        let mut insert = |body: &mut MutableBody, mut source: SourceInstruction, ops: Vec<Op>| {
            if quantified {
                if ops.iter().any(|op| !op.is_after()) {
                    let span = rustc_internal::internal(tcx, source.span(body.blocks()));
                    tcx.dcx()
                        .struct_span_err(
                            span,
                            "a quantifier predicate in a contract clause must not change memory, \
                             deallocate memory or run foreign code",
                        )
                        .with_note("Kani cannot check the effects of the code of a quantifier")
                        .emit();
                }
            } else if !ops.is_empty() {
                self.insert_ops(body, &mut source, ops);
                changed = true;
            }
        };
        for bb in blocks.iter().copied() {
            let fresh = fresh.get(&bb);
            // The terminator first, then the statements in reverse order, so that the splits
            // keep the indices of the instructions that are still to be instrumented. The
            // instrumentation of the terminator appends its temporaries to the statements of the
            // block: only the statements that were there before are instrumented.
            let statements = body.blocks()[bb].statements.len();
            let ops = self.terminator_ops(body, bb, fresh);
            insert(body, SourceInstruction::Terminator { bb }, ops);
            for idx in (0..statements).rev() {
                let ops = statement_ops(body, bb, idx, &address_taken, fresh);
                insert(body, SourceInstruction::Statement { idx, bb }, ops);
            }
        }
        if entry && !quantified {
            // The address-taken locals that live for the whole call: the arguments, and the
            // locals without storage markers. A function that runs in an evaluation was called by
            // it, so they are created by the evaluation.
            let all: Vec<_> = (0..body.blocks().len()).collect();
            let storage_live = storage_live_locals(body, &all);
            let mut entry: Vec<Local> = address_taken
                .into_iter()
                .filter(|local| *local != 0 && !storage_live.contains(local))
                .collect();
            entry.sort();
            if !entry.is_empty() {
                let mut source = if body.blocks()[0].statements.is_empty() {
                    SourceInstruction::Terminator { bb: 0 }
                } else {
                    SourceInstruction::Statement { idx: 0, bb: 0 }
                };
                for local in entry {
                    let mut temps = vec![];
                    let rvalue = Rvalue::AddressOf(RawPtrKind::Const, local.into());
                    let position = InsertPosition::Before;
                    let ptr = temp(body, rvalue, &mut source, position, &mut temps);
                    let ptr = Operand::Copy(ptr.into());
                    let mark = KaniModel::ClauseMarkOwned.into();
                    self.call_ptr(body, &mut source, position, mark, ptr, temps);
                }
                changed = true;
            }
        }
        changed
    }

    fn terminator_ops(
        &self,
        body: &MutableBody,
        bb: BasicBlockIdx,
        fresh: Option<&HashSet<Local>>,
    ) -> Vec<Op> {
        let locals = body.locals();
        let mut ops = vec![];
        match &body.blocks()[bb].terminator.kind {
            TerminatorKind::Call { func, args, destination, .. } => {
                let callee = callee(func, locals);
                // `clause_effects_check(value)` ends the evaluation: the code that uses the
                // value of the clause writes its destination.
                let ends_evaluation = matches!(
                    callee,
                    Callee::Direct(instance) if self.kani.is(instance, KaniHook::ClauseEffectsCheck)
                );
                if !ends_evaluation && checked_write(destination, fresh) {
                    ops.push(Op::WritePlace(destination.clone()));
                }
                let Callee::Direct(instance) = callee else {
                    // The body of the callee is instrumented, unless it is a foreign function,
                    // which a function pointer with a foreign ABI may point to.
                    if let TyKind::RigidTy(RigidTy::FnPtr(sig)) = func.ty(locals).unwrap().kind()
                        && !matches!(sig.value.abi, Abi::Rust | Abi::RustCall | Abi::RustCold)
                    {
                        ops.push(Op::Forbid(
                            "contract clause calls a function pointer with a foreign ABI, which \
                             may point to a foreign function"
                                .to_string(),
                        ));
                    }
                    return ops;
                };
                if instance.kind == InstanceKind::Intrinsic {
                    let pointers: &[usize] = match Intrinsic::from_instance(&instance) {
                        Intrinsic::AtomicAnd
                        | Intrinsic::AtomicCxchg
                        | Intrinsic::AtomicCxchgWeak
                        | Intrinsic::AtomicMax
                        | Intrinsic::AtomicMin
                        | Intrinsic::AtomicNand
                        | Intrinsic::AtomicOr
                        | Intrinsic::AtomicStore
                        | Intrinsic::AtomicUmax
                        | Intrinsic::AtomicUmin
                        | Intrinsic::AtomicXadd
                        | Intrinsic::AtomicXchg
                        | Intrinsic::AtomicXor
                        | Intrinsic::AtomicXsub
                        | Intrinsic::UnalignedVolatileStore
                        | Intrinsic::VolatileCopyMemory
                        | Intrinsic::VolatileCopyNonOverlappingMemory
                        | Intrinsic::VolatileSetMemory
                        | Intrinsic::VolatileStore
                        | Intrinsic::WriteBytes => &[0],
                        Intrinsic::Copy => &[1],
                        Intrinsic::TypedSwap => &[0, 1],
                        // These intrinsics write no memory.
                        Intrinsic::AddWithOverflow
                        | Intrinsic::AlignOf
                        | Intrinsic::AlignOfVal
                        | Intrinsic::ArithOffset
                        | Intrinsic::AssertInhabited
                        | Intrinsic::AssertMemUninitializedValid
                        | Intrinsic::AssertZeroValid
                        | Intrinsic::Assume
                        | Intrinsic::AtomicFence
                        | Intrinsic::AtomicLoad
                        | Intrinsic::AtomicSingleThreadFence
                        | Intrinsic::Bitreverse
                        | Intrinsic::BlackBox
                        | Intrinsic::Breakpoint
                        | Intrinsic::Bswap
                        | Intrinsic::CeilF32
                        | Intrinsic::CeilF64
                        | Intrinsic::CompareBytes
                        | Intrinsic::CopySignF32
                        | Intrinsic::CopySignF64
                        | Intrinsic::CosF32
                        | Intrinsic::CosF64
                        | Intrinsic::Ctlz
                        | Intrinsic::CtlzNonZero
                        | Intrinsic::Ctpop
                        | Intrinsic::Cttz
                        | Intrinsic::CttzNonZero
                        | Intrinsic::DiscriminantValue
                        | Intrinsic::ExactDiv
                        | Intrinsic::Exp2F32
                        | Intrinsic::Exp2F64
                        | Intrinsic::ExpF32
                        | Intrinsic::ExpF64
                        | Intrinsic::FabsF128
                        | Intrinsic::FabsF16
                        | Intrinsic::FabsF32
                        | Intrinsic::FabsF64
                        | Intrinsic::FaddFast
                        | Intrinsic::FdivFast
                        | Intrinsic::FloatToIntUnchecked
                        | Intrinsic::FloorF32
                        | Intrinsic::FloorF64
                        | Intrinsic::FmafF32
                        | Intrinsic::FmafF64
                        | Intrinsic::FmulFast
                        | Intrinsic::Forget
                        | Intrinsic::FsubFast
                        | Intrinsic::IsValStaticallyKnown
                        | Intrinsic::Likely
                        | Intrinsic::Log10F32
                        | Intrinsic::Log10F64
                        | Intrinsic::Log2F32
                        | Intrinsic::Log2F64
                        | Intrinsic::LogF32
                        | Intrinsic::LogF64
                        | Intrinsic::MaxNumF32
                        | Intrinsic::MaxNumF64
                        | Intrinsic::MinNumF32
                        | Intrinsic::MinNumF64
                        | Intrinsic::MulWithOverflow
                        | Intrinsic::PowF32
                        | Intrinsic::PowF64
                        | Intrinsic::PowIF32
                        | Intrinsic::PowIF64
                        | Intrinsic::PtrGuaranteedCmp
                        | Intrinsic::PtrOffsetFrom
                        | Intrinsic::PtrOffsetFromUnsigned
                        | Intrinsic::RawEq
                        | Intrinsic::RetagBoxToRaw
                        | Intrinsic::RotateLeft
                        | Intrinsic::RotateRight
                        | Intrinsic::RoundF32
                        | Intrinsic::RoundF64
                        | Intrinsic::RoundTiesEvenF32
                        | Intrinsic::RoundTiesEvenF64
                        | Intrinsic::SaturatingAdd
                        | Intrinsic::SaturatingSub
                        | Intrinsic::SinF32
                        | Intrinsic::SinF64
                        | Intrinsic::SimdAdd
                        | Intrinsic::SimdAnd
                        | Intrinsic::SimdDiv
                        | Intrinsic::SimdReduceAll
                        | Intrinsic::SimdReduceMax
                        | Intrinsic::SimdReduceMin
                        | Intrinsic::SimdRem
                        | Intrinsic::SimdEq
                        | Intrinsic::SimdExtract
                        | Intrinsic::SimdGe
                        | Intrinsic::SimdGt
                        | Intrinsic::SimdInsert
                        | Intrinsic::SimdLe
                        | Intrinsic::SimdLt
                        | Intrinsic::SimdMul
                        | Intrinsic::SimdNe
                        | Intrinsic::SimdOr
                        | Intrinsic::SimdShl
                        | Intrinsic::SimdShr
                        | Intrinsic::SimdShuffle(_)
                        | Intrinsic::SimdSplat
                        | Intrinsic::SimdSub
                        | Intrinsic::SimdXor
                        | Intrinsic::SizeOf
                        | Intrinsic::SizeOfVal
                        | Intrinsic::SqrtF32
                        | Intrinsic::SqrtF64
                        | Intrinsic::SubWithOverflow
                        | Intrinsic::Transmute
                        | Intrinsic::TruncF32
                        | Intrinsic::TruncF64
                        | Intrinsic::UnalignedVolatileLoad
                        | Intrinsic::UncheckedDiv
                        | Intrinsic::UncheckedRem
                        | Intrinsic::Unlikely
                        | Intrinsic::VolatileLoad
                        | Intrinsic::VtableSize
                        | Intrinsic::VtableAlign
                        | Intrinsic::WrappingAdd
                        | Intrinsic::WrappingMul
                        | Intrinsic::WrappingSub => &[],
                        // Codegen runs the fallback body of these intrinsics, which this pass
                        // instruments, or reports them as unsupported.
                        Intrinsic::Unimplemented { .. } => &[],
                    };
                    ops.extend(pointers.iter().map(|idx| Op::WritePtr(copy_operand(&args[*idx]))));
                } else if instance.is_foreign_item() {
                    let name = instance.name();
                    let short = name.rsplit("::").next().unwrap_or(&name);
                    // Classify a foreign function by the symbol that it links to, not by its Rust
                    // name, which `#[link_name]` can change: only the allocator shims of `alloc`
                    // are known by their Rust name. A symbol that a Rust function of the crate
                    // defines (`#[no_mangle]`, `#[export_name]`) runs that Rust body, which the
                    // pass does not see from here.
                    let symbol = instance.mangled_name();
                    let kind = if instance.def.krate().name == "alloc" {
                        short
                    } else if self.defines_symbol(&symbol) {
                        ""
                    } else {
                        symbol.as_str()
                    };
                    // The allocator functions are known only with the pointer types of their
                    // signature. A declaration with other types (e.g. `fn free(ptr: usize)`)
                    // links to the same function, whose effect on the memory of its argument the
                    // instrumentation cannot track: such a call is forbidden.
                    let pointer = |operand: Option<&Operand>| {
                        operand.and_then(|operand| operand.ty(locals).ok()).is_some_and(is_pointer)
                    };
                    let result = || destination.ty(locals).is_ok_and(is_pointer);
                    let known_signature = match kind {
                        "__rust_alloc" | "__rust_alloc_zeroed" | "malloc" | "calloc" => result(),
                        "__rust_dealloc" | "free" => pointer(args.first()),
                        "__rust_realloc" | "realloc" => pointer(args.first()) && result(),
                        _ => true,
                    };
                    let kind = if known_signature { kind } else { "" };
                    match kind {
                        "__rust_alloc" | "__rust_alloc_zeroed" | "malloc" | "calloc" => {
                            ops.push(Op::MarkPtr(destination.clone()))
                        }
                        "__rust_dealloc" | "free" => ops.push(Op::Dealloc(copy_operand(&args[0]))),
                        "__rust_realloc" | "realloc" => {
                            ops.push(Op::Dealloc(copy_operand(&args[0])));
                            ops.push(Op::MarkPtr(destination.clone()));
                        }
                        // Foreign functions that write no memory.
                        "memcmp" | "bcmp" | "strlen" | "memchr" => {}
                        // A marker of the allocation shims, which does nothing.
                        "__rust_no_alloc_shim_is_unstable_v2" => {}
                        _ => ops.push(Op::Forbid(format!(
                            "contract clause calls the foreign function `{short}`"
                        ))),
                    }
                } else if instance.name() == "alloc::alloc::exchange_malloc" {
                    // Codegen replaces this call by an allocation.
                    ops.push(Op::MarkPtr(destination.clone()));
                }
            }
            TerminatorKind::Drop { place, .. } => {
                if has_deref(place) {
                    ops.push(Op::WritePlace(place.clone()));
                }
            }
            TerminatorKind::InlineAsm { .. } => {
                ops.push(Op::Forbid("contract clause runs inline assembly".to_string()))
            }
            TerminatorKind::Goto { .. }
            | TerminatorKind::SwitchInt { .. }
            | TerminatorKind::Resume
            | TerminatorKind::Abort
            | TerminatorKind::Return
            | TerminatorKind::Unreachable
            | TerminatorKind::Assert { .. } => {}
        }
        ops
    }

    fn insert_ops(&self, body: &mut MutableBody, source: &mut SourceInstruction, ops: Vec<Op>) {
        debug!(?source, ?ops, "clause_effects insert_ops");
        let (after, before): (Vec<_>, Vec<_>) = ops.into_iter().partition(Op::is_after);
        let position = InsertPosition::Before;
        for op in before {
            let mut temps = vec![];
            match op {
                Op::WritePlace(place) => {
                    if is_zst(body, &place) {
                        continue;
                    }
                    let rvalue = Rvalue::AddressOf(RawPtrKind::Const, place);
                    let ptr = temp(body, rvalue, source, position, &mut temps);
                    let ptr = Operand::Copy(ptr.into());
                    self.call_ptr(
                        body,
                        source,
                        position,
                        KaniModel::ClauseWrite.into(),
                        ptr,
                        temps,
                    );
                }
                Op::WritePtr(ptr) => {
                    self.call_ptr(body, source, position, KaniModel::ClauseWrite.into(), ptr, temps)
                }
                Op::Dealloc(ptr) => self.call_ptr(
                    body,
                    source,
                    position,
                    KaniHook::ClauseDealloc.into(),
                    ptr,
                    temps,
                ),
                Op::Forbid(msg) => {
                    let span = source.span(body.blocks());
                    let msg = body.new_str_operand(&msg, span);
                    let hook = self.function(KaniHook::ClauseForbid);
                    let unit = scoped_local(body, Ty::new_tuple(&[]), source, position, &mut temps);
                    body.insert_call(&hook, source, position, vec![msg], unit.into());
                    end_temps(body, source, position, temps);
                }
                Op::MarkLocal(_) | Op::MarkPtr(_) => unreachable!(),
            }
        }
        let position = InsertPosition::After;
        for op in after {
            let mut temps = vec![];
            match op {
                Op::MarkLocal(local) => {
                    let rvalue = Rvalue::AddressOf(RawPtrKind::Const, local.into());
                    let ptr = temp(body, rvalue, source, position, &mut temps);
                    let ptr = Operand::Copy(ptr.into());
                    let mark = KaniModel::ClauseMarkOwned.into();
                    self.call_ptr(body, source, position, mark, ptr, temps);
                }
                Op::MarkPtr(place) => {
                    let mark = KaniModel::ClauseMarkOwned.into();
                    self.call_ptr(body, source, position, mark, Operand::Copy(place), temps)
                }
                Op::WritePlace(_) | Op::WritePtr(_) | Op::Dealloc(_) | Op::Forbid(_) => {
                    unreachable!()
                }
            }
        }
    }

    /// Cast the pointer `ptr` to `*const ()` and pass it to `function`. A `NonNull`, which the
    /// allocation shims take and return, is converted to its raw pointer. Ends the storage of
    /// `temps`, and of the temporaries that it creates, after the call. The type of `ptr` must
    /// satisfy [`is_pointer`].
    fn call_ptr(
        &self,
        body: &mut MutableBody,
        source: &mut SourceInstruction,
        position: InsertPosition,
        function: KaniFunction,
        mut ptr: Operand,
        mut temps: Vec<Local>,
    ) {
        let unit = Ty::new_tuple(&[]);
        let mut ty = ptr.ty(body.locals()).unwrap();
        if let Some(field_ty) = non_null_field(ty)
            && let Operand::Copy(place) | Operand::Move(place) = &ptr
        {
            let mut place = place.clone();
            place.projection.push(ProjectionElem::Field(0, field_ty));
            ptr = Operand::Copy(place);
            ty = field_ty;
        }
        // The field of `NonNull` is a pattern type over a raw pointer.
        if let TyKind::RigidTy(RigidTy::Pat(inner, _)) = ty.kind() {
            let rvalue = Rvalue::Cast(CastKind::Transmute, ptr, inner);
            ptr = Operand::Copy(temp(body, rvalue, source, position, &mut temps).into());
            ty = inner;
        }
        assert!(ty.kind().is_raw_ptr(), "unexpected pointer type `{ty}` in clause instrumentation");
        let rvalue = Rvalue::Cast(CastKind::PtrToPtr, ptr, Ty::new_ptr(unit, Mutability::Not));
        let thin = temp(body, rvalue, source, position, &mut temps);
        let function = self.function(function);
        let ret = scoped_local(body, unit, source, position, &mut temps);
        body.insert_call(&function, source, position, vec![Operand::Copy(thin.into())], ret.into());
        end_temps(body, source, position, temps);
    }
}

/// The type of the field of `ty`, if `ty` is the `NonNull` of `core`, which holds its pointer.
fn non_null_field(ty: Ty) -> Option<Ty> {
    match ty.kind() {
        TyKind::RigidTy(RigidTy::Adt(def, args))
            if def.krate().name == "core" && def.trimmed_name() == "NonNull" =>
        {
            Some(def.variants_iter().next()?.fields().first()?.ty_with_args(&args))
        }
        _ => None,
    }
}

/// Whether [`ClauseEffectPass::call_ptr`] can pass a value of type `ty` as a pointer: a raw
/// pointer, or a `NonNull`, whose field is a raw pointer or a pattern type over one.
fn is_pointer(ty: Ty) -> bool {
    let ty = non_null_field(ty).unwrap_or(ty);
    let ty = match ty.kind() {
        TyKind::RigidTy(RigidTy::Pat(inner, _)) => inner,
        _ => ty,
    };
    ty.kind().is_raw_ptr()
}

/// A new local with its storage started at `source`, recorded in `temps`.
///
/// The temporaries of the instrumentation have storage markers, so that codegen declares them
/// where they are used. A local without storage markers is declared at the entry of the
/// function, and DFCC checks a write to it in a loop with a loop contract against the frame of
/// the loop, which is costly and fails if the user's `loop_modifies` clause does not name it.
fn scoped_local(
    body: &mut MutableBody,
    ty: Ty,
    source: &mut SourceInstruction,
    position: InsertPosition,
    temps: &mut Vec<Local>,
) -> Local {
    let span = source.span(body.blocks());
    let local = body.new_local(ty, span, Mutability::Not);
    let stmt = Statement {
        kind: StatementKind::StorageLive(local),
        source_info: synthetic_source_info(span),
    };
    body.insert_stmt(stmt, source, position);
    temps.push(local);
    local
}

/// A new temporary with the value `rvalue` (see [`scoped_local`]).
fn temp(
    body: &mut MutableBody,
    rvalue: Rvalue,
    source: &mut SourceInstruction,
    position: InsertPosition,
    temps: &mut Vec<Local>,
) -> Local {
    let ty = rvalue_ty(&rvalue, body.locals());
    let local = scoped_local(body, ty, source, position, temps);
    body.assign_to(local.into(), rvalue, source, position);
    local
}

/// End the storage of `temps` at `source`.
fn end_temps(
    body: &mut MutableBody,
    source: &mut SourceInstruction,
    position: InsertPosition,
    temps: Vec<Local>,
) {
    let span = source.span(body.blocks());
    for local in temps {
        let stmt = Statement {
            kind: StatementKind::StorageDead(local),
            source_info: synthetic_source_info(span),
        };
        body.insert_stmt(stmt, source, position);
    }
}

/// An operation to insert around an instruction.
#[derive(Debug, Clone)]
enum Op {
    /// Check a write to `place` (before the instruction).
    WritePlace(Place),
    /// Check a write through the raw pointer `operand` (before the instruction).
    WritePtr(Operand),
    /// Check a deallocation through the raw pointer `operand` (before the instruction).
    Dealloc(Operand),
    /// Forbid the instruction in a clause.
    Forbid(String),
    /// Mark the local as created by the evaluation (after the instruction).
    MarkLocal(Local),
    /// Mark the object of the pointer in `place` as created by the evaluation (after the
    /// instruction).
    MarkPtr(Place),
}

impl Op {
    fn is_after(&self) -> bool {
        matches!(self, Op::MarkLocal(_) | Op::MarkPtr(_))
    }
}

/// Whether the pass checks a write to `place`: a write through a pointer, or, in a clause
/// region (`fresh` are the locals that it starts), a write to a local that the region does not
/// start, which may exist before the evaluation.
fn checked_write(place: &Place, fresh: Option<&HashSet<Local>>) -> bool {
    has_deref(place) || fresh.is_some_and(|fresh| !fresh.contains(&place.local))
}

fn statement_ops(
    body: &MutableBody,
    bb: BasicBlockIdx,
    idx: usize,
    address_taken: &HashSet<Local>,
    fresh: Option<&HashSet<Local>>,
) -> Vec<Op> {
    let write = |place: &Place| {
        if checked_write(place, fresh) { vec![Op::WritePlace(place.clone())] } else { vec![] }
    };
    match &body.blocks()[bb].statements[idx].kind {
        StatementKind::Assign(place, _) | StatementKind::SetDiscriminant { place, .. } => {
            write(place)
        }
        StatementKind::StorageLive(local) if address_taken.contains(local) => {
            vec![Op::MarkLocal(*local)]
        }
        StatementKind::Intrinsic(NonDivergingIntrinsic::CopyNonOverlapping(copy)) => {
            vec![Op::WritePtr(copy_operand(&copy.dst))]
        }
        // `StorageAlloc` is a no-op in Kani: a local gets its storage at `StorageLive` (see
        // `codegen_statement`).
        StatementKind::StorageLive(_)
        | StatementKind::StorageAlloc(_)
        | StatementKind::StorageDead(_)
        | StatementKind::FakeRead(..)
        | StatementKind::PlaceMention(_)
        | StatementKind::AscribeUserType { .. }
        | StatementKind::Coverage(_)
        | StatementKind::Intrinsic(NonDivergingIntrinsic::Assume(_))
        | StatementKind::ConstEvalCounter
        | StatementKind::Nop => vec![],
    }
}

/// Whether the code that `blocks` runs is trivial (see [`ClauseEffectPass::trivial_region`]).
/// `fresh` are the locals that the region starts, or `None` if all locals of `body` are fresh,
/// because the evaluation called it. Records the closures that it looks through in `closures`.
#[allow(clippy::too_many_arguments)]
fn trivial_blocks(
    tcx: TyCtxt,
    kani: &KaniLibrary,
    body: &Body,
    blocks: &[BasicBlockIdx],
    fresh: Option<&HashSet<Local>>,
    transformer: &mut BodyTransformation,
    closures: &mut Vec<Instance>,
    depth: usize,
) -> bool {
    let locals = body.locals();
    let writes_ok = |place: &Place| {
        let zst = place
            .ty(locals)
            .ok()
            .and_then(|ty| ty.layout().ok())
            .is_some_and(|layout| layout.shape().size.bytes() == 0);
        zst || (!has_deref(place) && fresh.is_none_or(|fresh| fresh.contains(&place.local)))
    };
    for bb in blocks {
        let block = &body.blocks[*bb];
        for stmt in &block.statements {
            let ok = match &stmt.kind {
                StatementKind::Assign(place, _) | StatementKind::SetDiscriminant { place, .. } => {
                    writes_ok(place)
                }
                StatementKind::Intrinsic(NonDivergingIntrinsic::CopyNonOverlapping(_)) => false,
                StatementKind::StorageLive(_)
                | StatementKind::StorageAlloc(_)
                | StatementKind::StorageDead(_)
                | StatementKind::FakeRead(..)
                | StatementKind::PlaceMention(_)
                | StatementKind::AscribeUserType { .. }
                | StatementKind::Coverage(_)
                | StatementKind::Intrinsic(NonDivergingIntrinsic::Assume(_))
                | StatementKind::ConstEvalCounter
                | StatementKind::Nop => true,
            };
            if !ok {
                return false;
            }
        }
        let ok = match &block.terminator.kind {
            TerminatorKind::Call { func, destination, .. } => {
                let callee = callee(func, locals);
                // `clause_effects_check(value)` ends the evaluation: the code that uses the value
                // writes its destination (see `terminator_ops`).
                let ends_evaluation = matches!(
                    callee,
                    Callee::Direct(instance) if kani.is(instance, KaniHook::ClauseEffectsCheck)
                );
                (ends_evaluation || writes_ok(destination))
                    && match callee {
                        Callee::Indirect => false,
                        Callee::Direct(instance) => match kani.function(instance) {
                            // A quantifier runs its predicate.
                            Some(KaniFunction::Hook(KaniHook::Forall | KaniHook::Exists)) => false,
                            Some(KaniFunction::Hook(_)) => true,
                            Some(KaniFunction::Model(model)) => {
                                matches!(
                                    model,
                                    KaniModel::EnterContractClause | KaniModel::ExitContractClause
                                )
                            }
                            Some(KaniFunction::Intrinsic(_)) => false,
                            None => {
                                let closure = matches!(
                                    instance.ty().kind(),
                                    TyKind::RigidTy(RigidTy::Closure(..))
                                );
                                if (closure || is_apply_closure(kani, instance))
                                    && depth < 2
                                    && instance.has_body()
                                {
                                    let callee_body = transformer.body(tcx, instance);
                                    let all: Vec<_> = (0..callee_body.blocks.len()).collect();
                                    if closure {
                                        closures.push(instance);
                                    }
                                    trivial_blocks(
                                        tcx,
                                        kani,
                                        &callee_body,
                                        &all,
                                        None,
                                        transformer,
                                        closures,
                                        depth + 1,
                                    )
                                } else {
                                    // E.g. the function to which the loop contract macros pass
                                    // the binding of `loop_decreases`.
                                    instance.has_body()
                                        && is_empty(&transformer.body(tcx, instance))
                                }
                            }
                        },
                    }
            }
            TerminatorKind::Drop { place, .. } => {
                place.ty(locals).is_ok_and(|ty| Instance::resolve_drop_in_place(ty).is_empty_shim())
            }
            TerminatorKind::InlineAsm { .. } => false,
            TerminatorKind::Goto { .. }
            | TerminatorKind::SwitchInt { .. }
            | TerminatorKind::Resume
            | TerminatorKind::Abort
            | TerminatorKind::Return
            | TerminatorKind::Unreachable
            | TerminatorKind::Assert { .. } => true,
        };
        if !ok {
            return false;
        }
    }
    true
}

/// Whether `body` does nothing: it returns right away, and its statements write at most a local
/// of zero size, such as the return place of a function that returns `()`. A call of such a
/// function needs no instrumentation, and it cannot panic.
fn is_empty(body: &Body) -> bool {
    let [block] = body.blocks.as_slice() else { return false };
    let zst = |place: &Place| {
        !has_deref(place)
            && place
                .ty(body.locals())
                .ok()
                .and_then(|ty| ty.layout().ok())
                .is_some_and(|layout| layout.shape().size.bytes() == 0)
    };
    matches!(block.terminator.kind, TerminatorKind::Return)
        && block.statements.iter().all(|stmt| match &stmt.kind {
            StatementKind::Assign(place, Rvalue::Use(Operand::Constant(_), _)) => zst(place),
            StatementKind::StorageLive(_)
            | StatementKind::StorageDead(_)
            | StatementKind::Nop
            | StatementKind::ConstEvalCounter => true,
            _ => false,
        })
}

/// The locals in which the contract macros save values: `remember_kani_internal_*` for `old`, and
/// the variables of `on_entry` and `prev`. A local counts only if a Kani attribute macro created
/// its name: user code cannot produce a variable whose name comes from that expansion, even when
/// it spells the same name, or passes it to the macro (its tokens keep their own span).
fn saved_values(tcx: TyCtxt, body: &Body) -> HashSet<Local> {
    body.var_debug_info
        .iter()
        .filter(|info| {
            let name = info.name.as_str();
            name.starts_with("remember_kani_internal_")
                || name.starts_with("__kani_onentry_var")
                || name.starts_with("__kani_prev_var")
        })
        .filter(|info| {
            let span = rustc_internal::internal(tcx, info.source_info.span);
            let expansion = span.ctxt().outer_expn_data();
            matches!(expansion.kind, ExpnKind::Macro(MacroKind::Attr, _))
                && expansion
                    .macro_def_id
                    .is_some_and(|def| tcx.crate_name(def.krate).as_str() == "kani_macros")
        })
        .filter_map(|info| info.local())
        .collect()
}

/// Remove the drops of the values that the contract macros save (`saved`), so that they leak:
/// they do not exist in the program, so their destructors are not part of its behavior. The
/// clause evaluation that creates such a value is checked; a destructor that runs later would
/// change the state of the program outside of any evaluation. Returns whether it changed `body`.
fn leak_saved_values(body: &mut Body, saved: &HashSet<Local>) -> bool {
    let mut changed = false;
    for block in &mut body.blocks {
        if let TerminatorKind::Drop { place, target, .. } = &block.terminator.kind
            && place.projection.is_empty()
            && saved.contains(&place.local)
        {
            block.terminator.kind = TerminatorKind::Goto { target: *target };
            changed = true;
        }
    }
    changed
}

/// Report an evaluation without a guard (a bracket of the loop contract macros) that the code can
/// leave without ending it: a `return`, a `?`, or a `break` or `continue` that leaves the clause,
/// possibly hidden in a macro, which the check of the contract macros cannot see. Leaving the
/// evaluation would skip its check, and leave the depth of evaluation raised, so that the
/// following evaluations would check nothing.
fn reject_early_exit(tcx: TyCtxt, body: &Body, region: &Region) {
    // The guard ends an evaluation that a `Return` leaves, but not a nested one that the code
    // left.
    if !region.unmatched && (region.guarded || region.exit.is_none()) {
        return;
    }
    // The call that starts the evaluation has the span of the clause.
    let span = body.blocks[region.enter].terminator.source_info.span;
    tcx.dcx()
        .struct_span_err(
            rustc_internal::internal(tcx, span),
            "a contract clause must not exit early with `return`, `?`, `break` or `continue`",
        )
        .with_note(
            "Kani checks the code of a loop contract expression after macro expansion, so this \
             also applies to an exit that a macro produces",
        )
        .emit();
}

/// The locals of a clause region (`blocks`) that the evaluation creates, so that a write to them
/// is not an effect: those whose storage starts in the region, those that only the region uses,
/// such as the temporaries of an expression, the return place, whose value is the result of the
/// function, not a part of the state of the program, and the variables in which the contract
/// macros save values (`saved`, see [`saved_values`]). The arguments exist before the region.
fn fresh_locals(body: &Body, blocks: &[BasicBlockIdx], saved: &HashSet<Local>) -> HashSet<Local> {
    struct Mentions(HashSet<Local>);
    impl MirVisitor for Mentions {
        fn visit_local(&mut self, local: &Local, _: PlaceContext, _: Location) {
            self.0.insert(*local);
        }
    }
    let region: HashSet<BasicBlockIdx> = blocks.iter().copied().collect();
    let mut inside = Mentions(HashSet::new());
    let mut outside = Mentions(HashSet::new());
    for (bb, block) in body.blocks.iter().enumerate() {
        // The storage markers of a local do not use its value.
        let mut block = block.clone();
        block.statements.retain(|stmt| {
            !matches!(stmt.kind, StatementKind::StorageLive(_) | StatementKind::StorageDead(_))
        });
        if region.contains(&bb) {
            inside.visit_basic_block(&block);
        } else {
            outside.visit_basic_block(&block);
        }
    }
    let started = blocks.iter().flat_map(|bb| &body.blocks[*bb].statements).filter_map(|stmt| {
        match stmt.kind {
            StatementKind::StorageLive(local) => Some(local),
            _ => None,
        }
    });
    // Only the contract macros write the variables in which they save values, and the program
    // cannot observe them. The loop contract pass moves their storage markers out of the region.
    let history = saved.iter().copied();
    let args = body.arg_locals().len();
    inside
        .0
        .into_iter()
        .filter(|local| *local > args && !outside.0.contains(local))
        .chain(started)
        .chain(history)
        .chain([0])
        .collect()
}

fn storage_live_locals(body: &MutableBody, blocks: &[BasicBlockIdx]) -> HashSet<Local> {
    blocks
        .iter()
        .flat_map(|bb| &body.blocks()[*bb].statements)
        .filter_map(|stmt| match stmt.kind {
            StatementKind::StorageLive(local) => Some(local),
            _ => None,
        })
        .collect()
}

fn has_deref(place: &Place) -> bool {
    place.projection.iter().any(|elem| matches!(elem, ProjectionElem::Deref))
}

fn is_zst(body: &MutableBody, place: &Place) -> bool {
    place
        .ty(body.locals())
        .ok()
        .and_then(|ty| ty.layout().ok())
        .is_some_and(|layout| layout.shape().size.bytes() == 0)
}

fn copy_operand(operand: &Operand) -> Operand {
    match operand {
        Operand::Move(place) => Operand::Copy(place.clone()),
        other => other.clone(),
    }
}

/// The locals whose address the body takes: by a reference or a raw borrow of a place in them,
/// or by a drop. A drop of a type without drop glue does not count: codegen skips it, and taking
/// the address of the local anyway would make DFCC track it in its write sets, which is costly.
fn address_taken_locals(body: &MutableBody) -> HashSet<Local> {
    let mut locals: HashSet<Local> =
        body.blocks()
            .iter()
            .flat_map(|block| &block.statements)
            .filter_map(|stmt| match &stmt.kind {
                StatementKind::Assign(
                    _,
                    Rvalue::Ref(_, _, place) | Rvalue::AddressOf(_, place),
                ) if !has_deref(place) => Some(place.local),
                _ => None,
            })
            .collect();
    locals.extend(body.blocks().iter().filter_map(|block| {
        match &block.terminator.kind {
            TerminatorKind::Drop { place, .. }
                if !has_deref(place)
                    && place
                        .ty(body.locals())
                        .is_ok_and(|ty| !Instance::resolve_drop_in_place(ty).is_empty_shim()) =>
            {
                Some(place.local)
            }
            _ => None,
        }
    }));
    locals
}
