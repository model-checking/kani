// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use crate::codegen_cprover_gotoc::GotocCtx;
use crate::kani_middle::attributes::{attr_value_str, attrs_by_path};
use cbmc::InternedString;
use cbmc::goto_program::{Expr, Stmt};
use rustc_data_structures::fx::FxHashMap;
use rustc_middle::ty::Instance as InstanceInternal;
use rustc_middle::ty::{TyCtxt, UpvarCapture};
use rustc_public::CrateDef;
use rustc_public::mir::mono::Instance;
use rustc_public::mir::{
    BasicBlockIdx, Body, Local, LocalDecl, Operand, Place, ProjectionElem, Rvalue, StatementKind,
    Terminator, TerminatorKind, visit::Location, visit::MirVisitor,
};
use rustc_public::rustc_internal;
use rustc_public::ty::{RigidTy, Span, TyKind};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};

/// This structure represents useful data about the function we are currently compiling.
#[derive(Debug)]
pub struct CurrentFnCtx<'tcx> {
    /// The GOTO block we are compiling into
    block: Vec<Stmt>,
    /// The codegen instance for the current function
    instance: Instance,
    /// The crate this function is from
    krate: String,
    /// The current instance. This is using the internal representation.
    instance_internal: InstanceInternal<'tcx>,
    /// A list of local declarations used to retrieve MIR component types.
    locals: Vec<LocalDecl>,
    /// The number of formal arguments of the current function (locals `1..=arg_count`).
    arg_count: usize,
    /// A list of pretty names for locals that corrspond to user variables.
    local_names: HashMap<Local, InternedString>,
    /// Collection of variables that are used in a reference or address-of expression.
    address_taken_locals: HashSet<Local>,
    /// Locals that a `Drop` terminator drops, in whole or in part, with drop glue that is not
    /// empty.
    dropped_locals: HashSet<Local>,
    /// Locals of contract-clause closures that hold copies of by-reference closure
    /// captures. See [CurrentFnCtx::is_capture_ref_local] for what qualifies.
    capture_ref_locals: HashSet<Local>,
    /// The symbol name of the current function
    name: String,
    /// A human readable pretty name for the current function
    readable_name: String,
    /// The interned version of `readable_name`. This allows us to avoid re-interning
    /// that string every time we want to use it internally.
    interned_readable_name: InternedString,
    /// The CBMC `#pragma check` directives implied by this function's
    /// `kanitool::disable_checks` attributes.
    ///
    /// Computed once here rather than per span: every `Location` this function produces carries
    /// them, and the leaked slice backing them would otherwise be reallocated for each span.
    pragmas: &'static [&'static str],
    /// A counter to enable creating temporary variables
    temp_var_counter: u64,
    /// The `#[kani::loop_decreases]` clauses of the function.
    loop_decreases: LoopDecreasesClauses,
    /// Whether the block being generated may run while a contract clause is evaluated (see
    /// `ClauseCode`).
    in_clause_code: bool,
    /// Whether the block being generated only runs while a contract clause is evaluated, without
    /// the calls that track the depth of evaluation (see `ClauseCode::always_contains`).
    always_in_clause: bool,
}

/// The `#[kani::loop_decreases]` clauses of a function (see `loop_decreases` in `kani_macros`),
/// while its body is generated.
#[derive(Debug, Default)]
pub struct LoopDecreasesClauses {
    /// The loop heads of the function, if loop contracts are enabled.
    pub loop_heads: HashSet<BasicBlockIdx>,
    /// The clause whose binding was generated last, until the head of its loop is generated.
    pub pending: Option<LoopDecreases>,
    /// The clauses by loop head, until the latch of their loop is generated.
    pub by_head: BTreeMap<BasicBlockIdx, LoopDecreases>,
}

/// The measure of a `#[kani::loop_decreases]` clause.
#[derive(Debug)]
pub struct LoopDecreases {
    /// The local of the binding of the clause.
    pub binding: Local,
    pub measure: Expr,
    /// Whether the measure is computed once, before the loop, so that the decreases check fails.
    pub computed_once: bool,
    /// The span of the binding, to report the clause if it is not attached to a loop.
    pub span: Span,
}

struct AddressTakenLocalsCollector<'a> {
    /// The local declarations of the body, for the types of dropped places.
    locals: &'a [LocalDecl],
    /// Locals whose address, or the address of a part of which (a field, an element, a variant's
    /// field), appears in `Rvalue::Ref` or `Rvalue::AddressOf` expressions.
    address_taken_locals: HashSet<Local>,
    /// Locals that a `Drop` terminator drops, in whole or in part, with drop glue that is not
    /// empty. The drop passes the address of the place to the glue (see `codegen_drop`), and a
    /// `Drop` implementation can keep that address. A drop with empty glue generates no code.
    dropped_locals: HashSet<Local>,
}

/// Whether `place` is in the memory of its local, i.e. does not go through a `Deref` (a place
/// that does is in the memory a pointer points to).
fn is_in_local(place: &Place) -> bool {
    !place.projection.iter().any(|elem| matches!(elem, ProjectionElem::Deref))
}

impl MirVisitor for AddressTakenLocalsCollector<'_> {
    fn visit_rvalue(&mut self, rvalue: &Rvalue, _location: Location) {
        match rvalue {
            Rvalue::Ref(_, _, p) | Rvalue::AddressOf(_, p) if is_in_local(p) => {
                self.address_taken_locals.insert(p.local);
            }
            _ => (),
        }
    }

    fn visit_terminator(&mut self, term: &Terminator, location: Location) {
        if let TerminatorKind::Drop { place, .. } = &term.kind
            && is_in_local(place)
        {
            // Without the type, assume that the glue runs code.
            let has_glue = match place.ty(self.locals) {
                Ok(ty) => !Instance::resolve_drop_in_place(ty).is_empty_shim(),
                Err(_) => true,
            };
            if has_glue {
                self.dropped_locals.insert(place.local);
            }
        }
        self.super_terminator(term, location);
    }
}

thread_local! {
    /// Stores (`readable_name`, `mangled_name`) pairs for each [Instance].
    pub static INSTANCE_NAME_CACHE: RefCell<FxHashMap<Instance, (String, String)>> = RefCell::new(FxHashMap::default());
}

/// Returns the (`readable_name`, `mangled_name`) pair for an [Instance] from the cache,
/// computing it if no entry exists.
///
/// The readable name is the stripped form from [crate::kani_middle::readable_name], not the
/// raw [Instance::name], so that callers can use the cached value directly. The stripping
/// depends only on the local crate name, which is fixed for a compilation session.
fn instance_names(instance: &Instance) -> (String, String) {
    INSTANCE_NAME_CACHE.with_borrow_mut(|cache| {
        cache
            .entry(*instance)
            .or_insert_with(|| {
                (crate::kani_middle::readable_name(*instance), instance.mangled_name())
            })
            .clone()
    })
}

/// Constructor
impl<'tcx> CurrentFnCtx<'tcx> {
    pub fn new(instance: Instance, gcx: &GotocCtx<'tcx, '_>, body: &Body) -> Self {
        let (readable_name, name) = instance_names(&instance);
        let instance_internal = rustc_internal::internal(gcx.tcx, instance);
        let pragmas = crate::codegen_cprover_gotoc::codegen::disabled_check_pragmas(gcx, &instance);
        let locals = body.locals().to_vec();
        let arg_count = body.arg_locals().len();
        let local_names = body
            .var_debug_info
            .iter()
            .filter_map(|info| info.local().map(|local| (local, (&info.name).into())))
            .collect::<HashMap<_, _>>();
        let mut visitor = AddressTakenLocalsCollector {
            locals: body.locals(),
            address_taken_locals: HashSet::new(),
            dropped_locals: HashSet::new(),
        };
        visitor.visit_body(body);
        let capture_ref_locals = compute_capture_ref_locals(
            gcx.tcx,
            instance_internal,
            body,
            &visitor.address_taken_locals,
        );
        Self {
            block: vec![],
            instance,
            instance_internal,
            krate: instance.def.krate().name,
            locals,
            arg_count,
            local_names,
            address_taken_locals: visitor.address_taken_locals,
            dropped_locals: visitor.dropped_locals,
            capture_ref_locals,
            name,
            interned_readable_name: (&readable_name).into(),
            readable_name,
            pragmas,
            temp_var_counter: 0,
            loop_decreases: LoopDecreasesClauses::default(),
            in_clause_code: false,
            always_in_clause: false,
        }
    }
}

/// Setters
impl CurrentFnCtx<'_> {
    /// Returns the current block, replacing it with an empty vector.
    pub fn extract_block(&mut self) -> Vec<Stmt> {
        std::mem::take(&mut self.block)
    }

    pub fn loop_decreases(&self) -> &LoopDecreasesClauses {
        &self.loop_decreases
    }

    /// Whether the block being generated may run while a contract clause is evaluated.
    pub fn in_clause_code(&self) -> bool {
        self.in_clause_code
    }

    /// Whether the block being generated only runs while a contract clause is evaluated.
    pub fn always_in_clause(&self) -> bool {
        self.always_in_clause
    }

    pub fn set_in_clause_code(&mut self, in_clause_code: bool, always_in_clause: bool) {
        self.in_clause_code = in_clause_code;
        self.always_in_clause = always_in_clause;
    }

    pub fn loop_decreases_mut(&mut self) -> &mut LoopDecreasesClauses {
        &mut self.loop_decreases
    }

    pub fn get_and_incr_counter(&mut self) -> u64 {
        let rval = self.temp_var_counter;
        self.temp_var_counter += 1;
        rval
    }

    pub fn push_onto_block(&mut self, s: Stmt) {
        self.block.push(s)
    }
}

/// Getters
impl<'tcx> CurrentFnCtx<'tcx> {
    /// The function we are currently compiling
    pub fn instance(&self) -> InstanceInternal<'tcx> {
        self.instance_internal
    }

    pub fn instance_stable(&self) -> Instance {
        self.instance
    }

    /// The name of the function we are currently compiling
    pub fn name(&self) -> String {
        self.name.clone()
    }

    /// The pretty name of the function we are currently compiling
    pub fn readable_name(&self) -> &str {
        &self.readable_name
    }

    pub fn interned_readable_name(&self) -> InternedString {
        self.interned_readable_name
    }

    /// The CBMC `#pragma check` directives implied by this function's `disable_checks` attributes.
    pub fn pragmas(&self) -> &'static [&'static str] {
        self.pragmas
    }

    pub fn locals(&self) -> &[LocalDecl] {
        &self.locals
    }

    /// The number of formal arguments of the current function; locals `1..=arg_count()`
    /// are the arguments.
    pub fn arg_count(&self) -> usize {
        self.arg_count
    }

    pub fn local_name(&self, local: Local) -> Option<InternedString> {
        self.local_names.get(&local).copied()
    }

    pub fn is_address_taken_local(&self, local: Local) -> bool {
        self.address_taken_locals.contains(&local)
    }

    /// Whether a `Drop` terminator of the current function drops `local`, or a part of it, with
    /// drop glue that is not empty.
    pub fn is_dropped_local(&self, local: Local) -> bool {
        self.dropped_locals.contains(&local)
    }

    /// Whether this function has any locals qualifying as capture-reference
    /// copies of a contract-clause closure (see [compute_capture_ref_locals]).
    pub fn has_capture_ref_locals(&self) -> bool {
        !self.capture_ref_locals.is_empty()
    }

    /// Whether `local` is a copy of a by-reference closure capture in a
    /// Kani-generated contract-clause closure. Dereferencing such a local only
    /// reads a local variable of the enclosing (necessarily live) stack frame,
    /// so pointer-validity checks on those dereferences are vacuous by
    /// construction.
    pub fn is_capture_ref_local(&self, local: Local) -> bool {
        self.capture_ref_locals.contains(&local)
    }
}

/// Utility functions
impl CurrentFnCtx<'_> {
    /// Is the current function from the `std` crate?
    pub fn is_std(&self) -> bool {
        self.krate == "std" || self.krate == "core"
    }
}

/// Compute the set of locals that are plain copies of by-reference closure
/// captures in a Kani-generated contract-clause closure.
///
/// Kani's function-contract instrumentation wraps every `requires`/`ensures`
/// clause in a closure that captures the contracted function's arguments by
/// reference. Evaluating a clause therefore loads each captured argument
/// through a reference that the instrumentation itself just created from a
/// live local of the enclosing frame — such loads cannot fail, yet CBMC's
/// `--pointer-check` instruments each of them with the full set of
/// pointer-validity checks. On contract-heavy code (e.g. the Rust standard
/// library) these vacuous checks make up the majority of all properties when
/// dependency contracts are asserted (the `-Zfunction-contracts` default).
///
/// A local `L` qualifies if all of the following hold, which together
/// guarantee that `*L` only reads a local of the enclosing, live stack frame:
/// * the current instance is a closure that takes its environment *by value*
///   (contract closures are called in place by the instrumentation; escaping
///   closures, which could outlive the frame their captures point into, are
///   called through a reference-typed environment and thus excluded),
/// * the innermost enclosing non-closure item carries a Kani contract
///   (`kanitool::checked_with`), i.e. the closure is contract machinery and
///   not arbitrary user code (we cannot use `kanitool::is_contract_generated`
///   due to <https://github.com/model-checking/kani/issues/3921>),
/// * the closure environment (local `_1`) is never written to,
/// * `L` is reference-typed, never address-taken, and its one and only
///   assignment is a direct copy/move of an environment field (`_1.i`).
///
/// Note that this deliberately only covers the *capture load* itself: if the
/// user-written clause expression dereferences the captured value again (e.g.
/// `#[requires(*ptr == 42)]`), that second dereference targets a different
/// local (assigned from `*L`, not from an environment field) and remains fully
/// checked.
fn compute_capture_ref_locals(
    tcx: TyCtxt,
    instance: InstanceInternal,
    body: &Body,
    address_taken_locals: &HashSet<Local>,
) -> HashSet<Local> {
    let def_id = instance.def_id();
    // Only closures with a by-value environment qualify.
    if !tcx.is_closure_like(def_id) || body.arg_locals().is_empty() {
        return HashSet::new();
    }
    let env_ty = body.locals()[1].ty;
    if !matches!(env_ty.kind(), TyKind::RigidTy(RigidTy::Closure(..))) {
        return HashSet::new();
    }
    // The innermost enclosing non-closure item must have a contract.
    let mut enclosing_id = tcx.opt_parent(def_id);
    while let Some(id) = enclosing_id {
        if !tcx.is_closure_like(id) {
            break;
        }
        enclosing_id = tcx.opt_parent(id);
    }
    let Some(enclosing_id) = enclosing_id else {
        return HashSet::new();
    };
    // Cheap pre-filter: `kanitool::checked_with` marks functions that carry a
    // Kani contract, so contract closures always live (transitively) inside
    // one. This mirrors `KaniAttributes::has_contract`, but works on internal
    // `DefId`s (the parent of a closure instance has no stable counterpart we
    // can reach from here). It is only a pre-filter — a user-written closure
    // inside a contracted function passes it too — so the actual soundness
    // gate is `is_generated_contract_closure` below.
    let checked_with_path = [
        rustc_span::symbol::Symbol::intern("kanitool"),
        rustc_span::symbol::Symbol::intern("checked_with"),
    ];
    if attrs_by_path(tcx, enclosing_id, &checked_with_path).next().is_none() {
        return HashSet::new();
    }
    // Positively identify this closure as one generated by the contract macros.
    // `kanitool::is_contract_generated` cannot be used for this
    // (<https://github.com/model-checking/kani/issues/3921>: the attribute sits
    // on the closure's `let` statement and is not reachable from the closure's
    // `DefId`), and `checked_with` alone is insufficient: a *user-written*
    // `FnOnce` closure inside a contracted function has the same by-value
    // environment and by-reference captures, but may escape the frame (e.g. a
    // boxed `dyn FnOnce` invoked after return via unsafe lifetime erasure), in
    // which case its capture load is a genuine dangling dereference that must
    // stay checked. See `tests/expected/function-contract/
    // capture_load_escaping_closure.rs`.
    if !is_generated_contract_closure(tcx, def_id) {
        return HashSet::new();
    }
    // Only *by-reference* captures of unprojected places qualify: for those,
    // the environment field is a reference that closure construction itself
    // created to a local of the enclosing (live) frame. A by-value capture
    // that happens to be of reference type (e.g. a `&mut` argument moved into
    // the closure) holds a caller-provided reference instead, and
    // dereferencing it must remain checked. Similarly, a by-reference capture
    // of a projected place (e.g. capturing `*val`) can point through a user
    // reference. Capture information is only available for local definitions;
    // closures from other crates conservatively get no suppression.
    let Some(local_def_id) = def_id.as_local() else {
        return HashSet::new();
    };
    let captures = tcx.closure_captures(local_def_id);
    let is_safe_capture_field = |idx: rustc_public::mir::FieldIdx| -> bool {
        captures.get(idx).is_some_and(|capture| {
            matches!(capture.info.capture_kind, UpvarCapture::ByRef(_))
                && capture.place.projections.is_empty()
        })
    };

    // Count writes to each local and identify environment-field copies.
    let mut writes: HashMap<Local, usize> = HashMap::new();
    let mut candidates: HashSet<Local> = HashSet::new();
    let mut count_write = |place: &Place, candidates: &mut HashSet<Local>| -> bool {
        if place.local == 1 {
            // The closure environment is written to: give up entirely.
            candidates.clear();
            return false;
        }
        if place.projection.is_empty() {
            *writes.entry(place.local).or_insert(0) += 1;
        }
        true
    };
    for block in &body.blocks {
        for stmt in &block.statements {
            if let StatementKind::Assign(place, rvalue) = &stmt.kind {
                if !count_write(place, &mut candidates) {
                    return HashSet::new();
                }
                if place.projection.is_empty()
                    && let Rvalue::Use(Operand::Copy(src) | Operand::Move(src), _) = rvalue
                    && src.local == 1
                    && src.projection.len() == 1
                    && let ProjectionElem::Field(field_idx, _) = src.projection[0]
                    && is_safe_capture_field(field_idx)
                {
                    candidates.insert(place.local);
                }
            }
        }
        if let TerminatorKind::Call { destination, .. } = &block.terminator.kind
            && !count_write(destination, &mut candidates)
        {
            return HashSet::new();
        }
    }
    candidates.retain(|local| {
        writes.get(local) == Some(&1)
            && !address_taken_locals.contains(local)
            && matches!(body.locals()[*local].ty.kind(), TyKind::RigidTy(RigidTy::Ref(..)))
    });
    candidates
}

/// Whether `closure_def_id` is a closure generated by Kani's function-contract
/// macros (a `requires`/`ensures`/`modifies` check, assert, replace, recursion
/// or wrapper closure), as opposed to a user-written closure that merely
/// happens to sit inside a contracted function.
///
/// `kanitool::is_contract_generated` would be the natural marker, but it sits
/// on the closure's `let` statement and is unreachable from the closure's
/// `DefId` (<https://github.com/model-checking/kani/issues/3921>). Instead we
/// rely on a structural invariant of the generated code: every macro-generated
/// contract closure is passed *by value* into one of the `kani_force_fn_once`
/// / `kani_force_fn_once_with_args` / `kani_register_contract` helpers in its
/// enclosing scope. Those helpers are Kani-internal (users cannot name them),
/// carry a `kanitool::fn_marker`, and survive MIR optimization, so we scan the
/// closure's immediate parent body for such a call whose argument operand has
/// this closure's type. User closures are boxed, stored, returned or called
/// directly and never flow into these helpers, so they are soundly excluded —
/// keeping pointer checks on their capture loads, which may dangle if the
/// closure escapes the enclosing frame.
fn is_generated_contract_closure(tcx: TyCtxt, closure_def_id: rustc_span::def_id::DefId) -> bool {
    let Some(parent) = tcx.opt_parent(closure_def_id) else {
        return false;
    };
    if !tcx.is_mir_available(parent) {
        return false;
    }
    let fn_marker_path = [
        rustc_span::symbol::Symbol::intern("kanitool"),
        rustc_span::symbol::Symbol::intern("fn_marker"),
    ];
    let parent_mir = tcx.optimized_mir(parent);
    for bb in parent_mir.basic_blocks.iter() {
        let rustc_middle::mir::TerminatorKind::Call { func, args, .. } = &bb.terminator.kind else {
            continue;
        };
        let Some((callee, _)) = func.const_fn_def() else {
            continue;
        };
        let marker = attrs_by_path(tcx, callee, &fn_marker_path).next().and_then(attr_value_str);
        if !matches!(
            marker.as_ref().map(|marker| marker.as_str()),
            Some("kani_force_fn_once" | "kani_force_fn_once_with_args" | "kani_register_contract")
        ) {
            continue;
        }
        for arg in args.iter() {
            if let rustc_middle::ty::TyKind::Closure(arg_def, _) =
                arg.node.ty(&parent_mir.local_decls, tcx).kind()
                && arg_def == closure_def_id
            {
                return true;
            }
        }
    }
    false
}
