// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! This module implements a cross-crate collector that allow us to find all items that
//! should be included in order to verify one or more proof harness.
//!
//! This module works as following:
//!   - Traverse all reachable items starting at the given starting points.
//!   - For every function, traverse its body and collect the following:
//!     - Constants / Static objects.
//!     - Functions that are called or have their address taken.
//!     - VTable methods for types that are coerced as unsized types.
//!   - For every static, collect initializer and drop functions.
//!
//! We have kept this module agnostic of any Kani code in case we can contribute this back to rustc.
//!
//! Note that this is a copy of `reachability.rs` that uses rustc_public but the public APIs are still
//! kept with internal APIs.
use tracing::{debug, debug_span, trace};

use rustc_data_structures::fingerprint::Fingerprint;
use rustc_data_structures::fx::FxHashSet;
use rustc_data_structures::stable_hash::{StableHash, StableHasher};
use rustc_middle::ty::{TyCtxt, VtblEntry};
use rustc_public::CrateItem;
use rustc_public::mir::alloc::{AllocId, GlobalAlloc};
use rustc_public::mir::mono::{Instance, InstanceKind, MonoItem, StaticDef};
use rustc_public::mir::{
    Body, CastKind, ConstOperand, MirVisitor, PointerCoercion, Rvalue, Terminator, TerminatorKind,
    visit::Location,
};
use rustc_public::rustc_internal;
use rustc_public::ty::{Allocation, ClosureKind, ConstantKind, RigidTy, Ty, TyKind};
use rustc_public::{CrateDef, ItemKind};
#[cfg(debug_assertions)]
use rustc_session::output::OutputType;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt::{Display, Formatter};
#[cfg(debug_assertions)]
use std::fs::File;
#[cfg(debug_assertions)]
use std::io::{BufWriter, Write};

use crate::kani_middle::coercion;
use crate::kani_middle::coercion::CoercionBase;
use crate::kani_middle::is_anon_static;
use crate::kani_middle::transform::BodyTransformation;

/// Collect all reachable items starting from the given starting points.
pub fn collect_reachable_items(
    tcx: TyCtxt,
    transformer: &mut BodyTransformation,
    starting_points: &[MonoItem],
) -> (Vec<MonoItem>, CallGraph) {
    // For each harness, collect items using the same collector.
    // I.e.: This will return any item that is reachable from one or more of the starting points.
    let mut collector = MonoItemsCollector::new(tcx, transformer);
    for item in starting_points {
        collector.collect(item.clone());
    }

    #[cfg(debug_assertions)]
    collector
        .call_graph
        .dump_dot(tcx, starting_points.first().cloned())
        .unwrap_or_else(|e| tracing::error!("Failed to dump call graph: {e}"));

    tcx.dcx().abort_if_errors();
    // Sort the result so code generation follows deterministic order.
    // This helps us to debug the code, but it also provides the user a good experience since the
    // order of the errors and warnings is stable.
    let mut sorted_items: Vec<_> = collector.collected.into_iter().collect();
    sorted_items.sort_by_cached_key(|item| to_fingerprint(tcx, item));
    (sorted_items, collector.call_graph)
}

/// Collect the items that `body` may call or take the address of, as reachability analysis
/// does: direct calls, drop glue, functions and closures that become function pointers, the
/// methods of the vtables the body creates, and the items in its constants.
///
/// Unlike [`collect_reachable_items`], this does not follow the collected items.
pub fn collect_body_items(tcx: TyCtxt, body: &Body) -> Vec<MonoItem> {
    let mut collector = MonoItemsFnCollector { tcx, collected: FxHashSet::default(), body };
    collector.visit_body(body);
    collector.collected.into_iter().map(|CollectedItem { item, .. }| item).collect()
}

/// Collect the items that the initializer of a static refers to, as reachability analysis does.
pub fn collect_static_items(tcx: TyCtxt, def: StaticDef) -> Vec<MonoItem> {
    if is_anon_static(tcx, def.def_id()) {
        return vec![];
    }
    let Ok(alloc) = def.eval_initializer() else { return vec![] };
    alloc.provenance.ptrs.iter().flat_map(|(_, prov)| collect_alloc_items(tcx, prov.0)).collect()
}

/// Collect all (top-level) items in the crate that matches the given predicate.
/// An item can only be a root if they are a non-generic function.
pub fn filter_crate_items<F>(tcx: TyCtxt, predicate: F) -> Vec<Instance>
where
    F: Fn(TyCtxt, Instance) -> bool,
{
    let crate_items = rustc_public::all_local_items();
    // Filter regular items.
    crate_items
        .iter()
        .filter_map(|item| {
            // Only collect monomorphic items.
            matches!(item.kind(), ItemKind::Fn)
                .then(|| {
                    Instance::try_from(*item)
                        .ok()
                        .and_then(|instance| predicate(tcx, instance).then_some(instance))
                })
                .flatten()
        })
        .collect::<Vec<_>>()
}

/// Reason for introducing an edge in the call graph.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
enum CollectionReason {
    DirectCall,
    IndirectCall,
    VTableMethod,
    Static,
    StaticDrop,
}

/// A destination of the edge in the call graph.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
struct CollectedItem {
    item: MonoItem,
    reason: CollectionReason,
}

struct MonoItemsCollector<'tcx, 'a> {
    /// The compiler context.
    tcx: TyCtxt<'tcx>,
    /// The body transformation object used to retrieve a transformed body.
    transformer: &'a mut BodyTransformation,
    /// Set of collected items used to avoid entering recursion loops.
    collected: FxHashSet<MonoItem>,
    /// Items enqueued for visiting.
    queue: Vec<MonoItem>,
    /// Call graph used for dataflow analysis.
    call_graph: CallGraph,
}

impl<'tcx, 'a> MonoItemsCollector<'tcx, 'a> {
    pub fn new(tcx: TyCtxt<'tcx>, transformer: &'a mut BodyTransformation) -> Self {
        MonoItemsCollector {
            tcx,
            collected: FxHashSet::default(),
            queue: vec![],
            call_graph: CallGraph::default(),
            transformer,
        }
    }

    /// Collects all reachable items starting from the given root.
    pub fn collect(&mut self, root: MonoItem) {
        debug!(?root, "collect");
        self.queue.push(root);
        self.reachable_items();
    }

    /// Traverses the call graph starting from the given root. For every function, we visit all
    /// instruction looking for the items that should be included in the compilation.
    fn reachable_items(&mut self) {
        while let Some(to_visit) = self.queue.pop() {
            if !self.collected.contains(&to_visit) {
                self.collected.insert(to_visit.clone());
                let next_items = match &to_visit {
                    MonoItem::Fn(instance) => self.visit_fn(*instance),
                    MonoItem::Static(static_def) => self.visit_static(*static_def),
                    MonoItem::GlobalAsm(_) => {
                        self.visit_asm(&to_visit);
                        vec![]
                    }
                };
                self.call_graph.add_edges(to_visit, &next_items);

                self.queue.extend(next_items.into_iter().filter_map(
                    |CollectedItem { item, .. }| (!self.collected.contains(&item)).then_some(item),
                ));
            }
        }
    }

    /// Visit a function and collect all mono-items reachable from its instructions.
    fn visit_fn(&mut self, instance: Instance) -> Vec<CollectedItem> {
        let _guard = debug_span!("visit_fn", function=?instance).entered();
        let body = self.transformer.body_ref(self.tcx, instance);
        let mut collector =
            MonoItemsFnCollector { tcx: self.tcx, collected: FxHashSet::default(), body };
        collector.visit_body(body);
        collector.collected.into_iter().collect()
    }

    /// Visit a static object and collect drop / initialization functions.
    fn visit_static(&mut self, def: StaticDef) -> Vec<CollectedItem> {
        let _guard = debug_span!("visit_static", ?def).entered();
        let mut next_items = vec![];

        // Collect drop function, unless it's an anonymous static.
        if !is_anon_static(self.tcx, def.def_id()) {
            let static_ty = def.ty();
            let instance = Instance::resolve_drop_in_place(static_ty);
            next_items.push(CollectedItem {
                item: instance.into(),
                reason: CollectionReason::StaticDrop,
            });

            // Collect initialization.
            let alloc = def.eval_initializer().unwrap();
            debug!(?alloc, "visit_static: initializer");
            for (_, prov) in alloc.provenance.ptrs {
                next_items.extend(
                    collect_alloc_items(self.tcx, prov.0)
                        .into_iter()
                        .map(|item| CollectedItem { item, reason: CollectionReason::Static }),
                );
            }
        }

        next_items
    }

    /// Visit global assembly and collect its item.
    fn visit_asm(&mut self, item: &MonoItem) {
        debug!(?item, "visit_asm");
    }
}

struct MonoItemsFnCollector<'a, 'tcx> {
    tcx: TyCtxt<'tcx>,
    collected: FxHashSet<CollectedItem>,
    body: &'a Body,
}

impl MonoItemsFnCollector<'_, '_> {
    /// Collect the implementation of all trait methods and its supertrait methods for the given
    /// concrete type.
    fn collect_vtable_methods(&mut self, concrete_ty: Ty, trait_ty: Ty) {
        trace!(?concrete_ty, ?trait_ty, "collect_vtable_methods");
        let concrete_kind = concrete_ty.kind();
        let trait_kind = trait_ty.kind();

        assert!(!concrete_kind.is_trait(), "expected a concrete type, but found `{concrete_ty:?}`");
        assert!(trait_kind.is_trait(), "expected a trait `{trait_ty:?}`");
        if let Some(principal) = trait_kind.trait_principal() {
            // A trait object type can have multiple trait bounds but up to one non-auto-trait
            // bound. This non-auto-trait, named principal, is the only one that can have methods.
            // https://doc.rust-lang.org/reference/special-types-and-traits.html#auto-traits
            let trait_ref = rustc_internal::internal(self.tcx, principal.with_self_ty(concrete_ty));
            let trait_ref = self.tcx.instantiate_bound_regions_with_erased(trait_ref);

            // Walk all methods of the trait, including those of its supertraits
            let entries =
                self.tcx.vtable_entries(trait_ref).unwrap_or_else(|guar| guar.raise_fatal());
            let methods = entries.iter().filter_map(|entry| match entry {
                VtblEntry::MetadataAlign
                | VtblEntry::MetadataDropInPlace
                | VtblEntry::MetadataSize
                | VtblEntry::Vacant => None,
                VtblEntry::TraitVPtr(_) => {
                    // all super trait items already covered, so skip them.
                    None
                }
                VtblEntry::Method(instance) => {
                    let instance = rustc_internal::stable(instance);
                    should_codegen_locally(&instance).then_some(MonoItem::Fn(instance))
                }
            });
            trace!(methods=?methods.clone().collect::<Vec<_>>(), "collect_vtable_methods");
            self.collected.extend(
                methods.map(|item| CollectedItem { item, reason: CollectionReason::VTableMethod }),
            );
        }

        // Add the destructor for the concrete type.
        let instance = Instance::resolve_drop_in_place(concrete_ty);
        self.collect_instance(instance, false);
    }

    /// Collect an instance depending on how it is used (invoked directly or via fn_ptr).
    fn collect_instance(&mut self, instance: Instance, is_direct_call: bool) {
        let should_collect = match instance.kind {
            InstanceKind::Virtual { .. } => {
                // Instance definition has no body.
                assert!(is_direct_call, "Expected direct call {instance:?}");
                false
            }
            InstanceKind::LlvmIntrinsic => {
                // LLVM intrinsics have no Rust body to collect.
                assert!(is_direct_call, "Expected direct call {instance:?}");
                false
            }
            InstanceKind::Intrinsic => {
                // Intrinsics may have a fallback body.
                assert!(is_direct_call, "Expected direct call {instance:?}");
                // Collect the fallback body only if codegen uses it.
                !crate::intrinsics::uses_kani_model(&instance)
            }
            InstanceKind::Shim | InstanceKind::Item => true,
        };
        if should_collect && should_codegen_locally(&instance) {
            trace!(?instance, "collect_instance");
            let reason = if is_direct_call {
                CollectionReason::DirectCall
            } else {
                CollectionReason::IndirectCall
            };
            self.collected.insert(CollectedItem { item: instance.into(), reason });
        }
    }

    /// Collect constant values represented by static variables.
    fn collect_allocation(&mut self, alloc: &Allocation) {
        debug!(?alloc, "collect_allocation");
        for (_, id) in &alloc.provenance.ptrs {
            self.collected.extend(
                collect_alloc_items(self.tcx, id.0)
                    .into_iter()
                    .map(|item| CollectedItem { item, reason: CollectionReason::Static }),
            )
        }
    }
}

/// Visit every instruction in a function and collect the following:
/// 1. Every function / method / closures that may be directly invoked.
/// 2. Every function / method / closures that may have their address taken.
/// 3. Every method that compose the impl of a trait for a given type when there's a conversion
///    from the type to the trait.
///    - I.e.: If we visit the following code:
///      ```
///      let var = MyType::new();
///      let ptr : &dyn MyTrait = &var;
///      ```
///      We collect the entire implementation of `MyTrait` for `MyType`.
/// 4. Every Static variable that is referenced in the function or constant used in the function.
/// 5. Drop glue.
/// 6. Static Initialization
///
/// Remark: This code has been mostly taken from `rustc_monomorphize::collector::MirNeighborCollector`.
impl MirVisitor for MonoItemsFnCollector<'_, '_> {
    /// Collect the following:
    /// - Trait implementations when casting from concrete to dyn Trait.
    /// - Functions / Closures that have their address taken.
    /// - Thread Local.
    fn visit_rvalue(&mut self, rvalue: &Rvalue, location: Location) {
        trace!(rvalue=?*rvalue, "visit_rvalue");

        match *rvalue {
            Rvalue::Cast(
                CastKind::PointerCoercion(PointerCoercion::Unsize),
                ref operand,
                target,
            ) => {
                // Check if the conversion include casting a concrete type to a trait type.
                // If so, collect items from the impl `Trait for Concrete {}`.
                let target_ty = target;
                let source_ty = operand.ty(self.body.locals()).unwrap();
                let (src_ty, dst_ty) = extract_unsize_coercion(self.tcx, source_ty, target_ty);
                if !src_ty.kind().is_trait() && dst_ty.kind().is_trait() {
                    debug!(?src_ty, ?dst_ty, "collect_vtable_methods");
                    self.collect_vtable_methods(src_ty, dst_ty);
                }
            }
            Rvalue::Cast(
                CastKind::PointerCoercion(PointerCoercion::ReifyFnPointer(_)),
                ref operand,
                _,
            ) => {
                let fn_kind = operand.ty(self.body.locals()).unwrap().kind();
                if let RigidTy::FnDef(fn_def, args) = fn_kind.rigid().unwrap() {
                    let instance = Instance::resolve_for_fn_ptr(*fn_def, args).unwrap();
                    self.collect_instance(instance, false);
                } else {
                    unreachable!("Expected FnDef type, but got: {:?}", fn_kind);
                }
            }
            Rvalue::Cast(
                CastKind::PointerCoercion(PointerCoercion::ClosureFnPointer(_)),
                ref operand,
                _,
            ) => {
                let source_ty = operand.ty(self.body.locals()).unwrap();
                match source_ty.kind().rigid().unwrap() {
                    RigidTy::Closure(def_id, args) => {
                        let instance =
                            Instance::resolve_closure(*def_id, args, ClosureKind::FnOnce)
                                .expect("failed to normalize and resolve closure during codegen");
                        self.collect_instance(instance, false);
                    }
                    _ => unreachable!("Unexpected type: {:?}", source_ty),
                }
            }
            Rvalue::ThreadLocalRef(item) => {
                trace!(?item, "visit_rvalue thread_local");
                let item = MonoItem::Static(StaticDef::try_from(item).unwrap());
                self.collected.insert(CollectedItem { item, reason: CollectionReason::Static });
            }
            _ => { /* not interesting */ }
        }

        self.super_rvalue(rvalue, location);
    }

    /// Collect constants that are represented as static variables.
    fn visit_const_operand(&mut self, constant: &ConstOperand, location: Location) {
        debug!(?constant, ?location, literal=?constant.const_, "visit_constant");
        let allocation = match constant.const_.kind() {
            ConstantKind::Allocated(allocation) => allocation,
            ConstantKind::Unevaluated(_) => {
                // Instance bodies are monomorphic, so their constants are evaluated when the
                // body is built. A constant is only left unevaluated if its evaluation failed,
                // e.g., a type too big for the target architecture, in which case the error
                // has already been reported. Skip the constant and let
                // `collect_reachable_items` abort compilation once collection finishes.
                // See <https://github.com/model-checking/kani/issues/4814>.
                assert!(
                    self.tcx.dcx().has_errors().is_some(),
                    "Instance with polymorphic constant: `{constant:?}`"
                );
                return;
            }
            ConstantKind::Param(_) => unreachable!("Unexpected parameter constant: {constant:?}"),
            ConstantKind::ZeroSized => {
                // Nothing to do here.
                return;
            }
            ConstantKind::Ty(_) => {
                // Nothing to do here.
                return;
            }
        };
        self.collect_allocation(allocation);
    }

    /// Collect function calls.
    fn visit_terminator(&mut self, terminator: &Terminator, location: Location) {
        trace!(?terminator, ?location, "visit_terminator");

        match terminator.kind {
            TerminatorKind::Call { ref func, .. } => {
                let fn_ty = func.ty(self.body.locals()).unwrap();
                if let TyKind::RigidTy(RigidTy::FnDef(fn_def, args)) = fn_ty.kind() {
                    let instance = Instance::resolve(fn_def, &args).unwrap();
                    self.collect_instance(instance, true);
                } else {
                    assert!(
                        matches!(fn_ty.kind().rigid(), Some(RigidTy::FnPtr(..))),
                        "Unexpected type: {fn_ty:?}"
                    );
                }
            }
            TerminatorKind::Drop { ref place, .. } => {
                let place_ty = place.ty(self.body.locals()).unwrap();
                let instance = Instance::resolve_drop_in_place(place_ty);
                self.collect_instance(instance, true);
            }
            TerminatorKind::InlineAsm { .. } => {
                // We don't support inline assembly. This shall be replaced by an unsupported
                // construct during codegen.
            }
            TerminatorKind::Abort | TerminatorKind::Assert { .. } => {
                // We generate code for this without invoking any lang item.
            }
            TerminatorKind::Goto { .. }
            | TerminatorKind::SwitchInt { .. }
            | TerminatorKind::Resume
            | TerminatorKind::Return
            | TerminatorKind::Unreachable => {}
        }

        self.super_terminator(terminator, location);
    }

    /// Collect any function definition that may occur as a type.
    ///
    /// The codegen stage will require the definition to be available.
    /// This is a conservative approach, since there are cases where the function is never
    /// actually used, so we don't need the body.
    ///
    /// Another alternative would be to lazily declare functions, but it would require a bigger
    /// change to codegen.
    fn visit_ty(&mut self, ty: &Ty, _: Location) {
        if let TyKind::RigidTy(RigidTy::FnDef(def, args)) = ty.kind() {
            let instance = Instance::resolve(def, &args).unwrap();
            self.collect_instance(instance, true);
        }
        self.super_ty(ty);
    }
}

fn extract_unsize_coercion(tcx: TyCtxt, orig_ty: Ty, dst_trait: Ty) -> (Ty, Ty) {
    let CoercionBase { src_ty, dst_ty } = coercion::extract_unsize_casting(
        tcx,
        rustc_internal::internal(tcx, orig_ty),
        rustc_internal::internal(tcx, dst_trait),
    );
    (rustc_internal::stable(src_ty), rustc_internal::stable(dst_ty))
}

/// Convert a `MonoItem` into a stable `Fingerprint` which can be used as a stable hash across
/// compilation sessions. This allow us to provide a stable deterministic order to codegen.
fn to_fingerprint(tcx: TyCtxt, item: &MonoItem) -> Fingerprint {
    tcx.with_stable_hashing_context(|mut hcx| {
        let mut hasher = StableHasher::new();
        rustc_internal::internal(tcx, item).stable_hash(&mut hcx, &mut hasher);
        hasher.finish()
    })
}

/// Return whether we should include the item into codegen.
fn should_codegen_locally(instance: &Instance) -> bool {
    !instance.is_foreign_item()
}

fn collect_alloc_items(tcx: TyCtxt, alloc_id: AllocId) -> Vec<MonoItem> {
    trace!(?alloc_id, "collect_alloc_items");
    let mut items = vec![];
    match GlobalAlloc::from(alloc_id) {
        GlobalAlloc::Static(def) => {
            if is_anon_static(tcx, def.def_id()) {
                let alloc = def.eval_initializer().unwrap();
                items.extend(
                    alloc
                        .provenance
                        .ptrs
                        .iter()
                        .flat_map(|(_, prov)| collect_alloc_items(tcx, prov.0)),
                );
            } else {
                // This differ from rustc's collector since rustc does not include static from
                // upstream crates.
                let instance = Instance::try_from(CrateItem::from(def)).unwrap();
                should_codegen_locally(&instance).then(|| items.push(MonoItem::from(def)));
            }
        }
        GlobalAlloc::Function(instance) => {
            should_codegen_locally(&instance).then(|| items.push(MonoItem::from(instance)));
        }
        GlobalAlloc::Memory(alloc) => {
            items.extend(
                alloc.provenance.ptrs.iter().flat_map(|(_, prov)| collect_alloc_items(tcx, prov.0)),
            );
        }
        vtable_alloc @ GlobalAlloc::VTable(..) => {
            let vtable_id = vtable_alloc.vtable_allocation().unwrap();
            items = collect_alloc_items(tcx, vtable_id);
        }
        GlobalAlloc::TypeId { ty: _ } => {}
    };
    items
}

/// Call graph with edges annotated with the reason why they were added to the graph.
#[derive(Debug, Default)]
pub struct CallGraph {
    /// Nodes of the graph.
    nodes: HashSet<Node>,
    /// Edges of the graph.
    edges: HashMap<Node, Vec<CollectedNode>>,
    /// Since the graph is directed, we also store back edges.
    back_edges: HashMap<Node, Vec<CollectedNode>>,
}

/// How [`CallGraph::first_reached`] reaches an item: in code that may start a contract check
/// (`Live`), or only in code that runs while Kani evaluates a contract clause, or that never
/// runs (`ClauseOnly`). A call made there cannot start a check, but a function pointer or a
/// trait object created there can be called later, in live code.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Reach {
    Live,
    ClauseOnly,
}

/// Newtype around MonoItem.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
struct Node(pub MonoItem);

/// Newtype around CollectedItem.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
struct CollectedNode(pub CollectedItem);

impl CallGraph {
    /// The items that satisfy `stop` and that are reachable from `roots` along a path whose
    /// other items do not satisfy `stop`, i.e., the first items on each path that satisfy it,
    /// and that the search reaches in [`Reach::Live`] code.
    ///
    /// The search starts at `roots` in live code. For each edge, `reach` says how the search
    /// reaches the destination, given the source, how the search reached it, the destination,
    /// and whether the edge is a direct call (otherwise the source refers to the destination,
    /// for example by creating a function pointer or a vtable). An item that satisfies `stop` is
    /// not followed.
    ///
    /// The result is sorted by the length of the shortest such path (the number of edges from
    /// `roots`, whether or not the code that they come from runs), then by name, then by mangled
    /// name, so that the order does not depend on hashing or on the order of the edges.
    pub fn first_reached(
        &self,
        roots: &[MonoItem],
        stop: impl Fn(&MonoItem) -> bool,
        reach: impl Fn(&MonoItem, Reach, &MonoItem, bool) -> Reach,
    ) -> Vec<MonoItem> {
        // A breadth-first search finds each item at its shortest distance. An item can be
        // reached both ways, so the search visits each pair of an item and a `Reach` once.
        let mut visited: HashSet<(MonoItem, Reach)> = HashSet::new();
        let mut queue: VecDeque<(MonoItem, Reach, usize)> =
            roots.iter().map(|item| (item.clone(), Reach::Live, 0)).collect();
        let mut reached: Vec<(MonoItem, usize)> = vec![];
        while let Some((item, how, distance)) = queue.pop_front() {
            if !visited.insert((item.clone(), how)) {
                continue;
            }
            if stop(&item) {
                // `visited` holds each pair once, so an item is pushed at most once.
                if how == Reach::Live {
                    reached.push((item, distance));
                }
                continue;
            }
            if let Some(edges) = self.edges.get(&Node(item.clone())) {
                queue.extend(edges.iter().map(|CollectedNode(collected)| {
                    let direct = collected.reason == CollectionReason::DirectCall;
                    (
                        collected.item.clone(),
                        reach(&item, how, &collected.item, direct),
                        distance + 1,
                    )
                }));
            }
        }
        reached.sort_by_cached_key(|(item, distance)| {
            let mangled = match item {
                MonoItem::Fn(instance) => instance.mangled_name(),
                _ => String::new(),
            };
            (*distance, Node(item.clone()).to_string(), mangled)
        });
        reached.into_iter().map(|(item, _)| item).collect()
    }

    /// The items that `item` reaches by an edge of the graph: a call, a function pointer or a
    /// trait object that it creates, a static that it reads, or the drop of a static.
    pub fn successors(&self, item: &MonoItem) -> impl Iterator<Item = &MonoItem> {
        self.edges
            .get(&Node(item.clone()))
            .into_iter()
            .flatten()
            .map(|CollectedNode(collected)| &collected.item)
    }

    /// Reachable statics in deterministic order, including those without a MIR body.
    pub fn statics(&self, tcx: TyCtxt) -> Vec<StaticDef> {
        let mut statics: Vec<_> = self
            .nodes
            .iter()
            .filter_map(|node| match node.0 {
                MonoItem::Static(def) => Some(def),
                _ => None,
            })
            .collect();
        statics.sort_by_cached_key(|def| to_fingerprint(tcx, &MonoItem::Static(*def)));
        statics
    }

    /// The functions that some code can call without naming them: the functions that are
    /// converted to function pointers, the methods and destructors of the vtables that are
    /// created, and the functions that constants and statics refer to.
    pub fn indirect_targets(&self) -> impl Iterator<Item = &MonoItem> {
        self.edges.values().flatten().filter_map(|CollectedNode(collected)| {
            (matches!(collected.item, MonoItem::Fn(_))
                && matches!(
                    collected.reason,
                    CollectionReason::IndirectCall
                        | CollectionReason::VTableMethod
                        | CollectionReason::Static
                ))
            .then_some(&collected.item)
        })
    }

    /// Add a new node into a graph.
    fn add_node(&mut self, item: MonoItem) {
        let node = Node(item);
        self.nodes.insert(node.clone());
        self.edges.entry(node.clone()).or_default();
        self.back_edges.entry(node).or_default();
    }

    /// Add a new edge "from" -> "to".
    fn add_edge(&mut self, from: MonoItem, to: MonoItem, collection_reason: CollectionReason) {
        let from_node = Node(from.clone());
        let to_node = Node(to.clone());
        self.add_node(from.clone());
        self.add_node(to.clone());
        self.edges
            .get_mut(&from_node)
            .unwrap()
            .push(CollectedNode(CollectedItem { item: to, reason: collection_reason }));
        self.back_edges
            .get_mut(&to_node)
            .unwrap()
            .push(CollectedNode(CollectedItem { item: from, reason: collection_reason }));
    }

    /// Add multiple new edges for the "from" node.
    fn add_edges(&mut self, from: MonoItem, to: &[CollectedItem]) {
        self.add_node(from.clone());
        for CollectedItem { item, reason } in to {
            self.add_edge(from.clone(), item.clone(), *reason);
        }
    }

    /// Print the graph in DOT format to a file.
    /// See <https://graphviz.org/doc/info/lang.html> for more information.
    #[cfg(debug_assertions)]
    fn dump_dot(&self, tcx: TyCtxt, initial: Option<MonoItem>) -> std::io::Result<()> {
        if let Ok(target) = std::env::var("KANI_REACH_DEBUG") {
            debug!(?target, "dump_dot");
            let name = initial.map(|item| Node(item).to_string()).unwrap_or_default();
            let outputs = tcx.output_filenames(());
            let base_path = outputs.path(OutputType::Metadata);
            let file_stem = format!(
                "{}_{}.dot",
                base_path.as_path().file_stem().unwrap().to_string_lossy(),
                name
            );
            let path = base_path.as_path().parent().unwrap().join(file_stem);
            let out_file = File::create(path)?;
            let mut writer = BufWriter::new(out_file);
            writeln!(writer, "digraph ReachabilityGraph {{")?;
            if target.is_empty() {
                self.dump_all(&mut writer)?;
            } else {
                // Only dump nodes that led the reachability analysis to the target node.
                self.dump_reason(&mut writer, &target)?;
            }
            writeln!(writer, "}}")?;
        }

        Ok(())
    }

    /// Write all notes to the given writer.
    #[cfg(debug_assertions)]
    fn dump_all<W: Write>(&self, writer: &mut W) -> std::io::Result<()> {
        tracing::info!(nodes=?self.nodes.len(), edges=?self.edges.len(), "dump_all");
        for node in &self.nodes {
            writeln!(writer, r#""{node}""#)?;
            for succ in self.edges.get(node).unwrap() {
                let reason = succ.0.reason;
                writeln!(writer, r#""{node}" -> "{succ}" [label={reason:?}] "#)?;
            }
        }
        Ok(())
    }

    /// Write all notes that may have led to the discovery of the given target.
    #[cfg(debug_assertions)]
    fn dump_reason<W: Write>(&self, writer: &mut W, target: &str) -> std::io::Result<()> {
        let mut queue: Vec<Node> =
            self.nodes.iter().filter(|item| item.to_string().contains(target)).cloned().collect();
        let mut visited: HashSet<Node> = HashSet::default();
        tracing::info!(target=?queue, nodes=?self.nodes.len(), edges=?self.edges.len(), "dump_reason");
        while let Some(to_visit) = queue.pop() {
            if !visited.contains(&to_visit) {
                visited.insert(to_visit.clone());
                queue.extend(
                    self.back_edges
                        .get(&to_visit)
                        .unwrap()
                        .iter()
                        .map(|item| Node::from(item.clone())),
                );
            }
        }

        for node in &visited {
            writeln!(writer, r#""{node}""#)?;
            let edges = self.edges.get(node).unwrap();
            for succ in edges.iter().filter(|item| {
                let node = Node::from((*item).clone());
                visited.contains(&node)
            }) {
                let reason = succ.0.reason;
                writeln!(writer, r#""{node}" -> "{succ}" [label={reason:?}] "#)?;
            }
        }
        Ok(())
    }
}

impl Display for Node {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match &self.0 {
            MonoItem::Fn(instance) => write!(f, "{}", instance.name()),
            MonoItem::Static(def) => write!(f, "{}", def.name()),
            MonoItem::GlobalAsm(asm) => write!(f, "{asm:?}"),
        }
    }
}

impl Display for CollectedNode {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match &self.0.item {
            MonoItem::Fn(instance) => write!(f, "{}", instance.name()),
            MonoItem::Static(def) => write!(f, "{}", def.name()),
            MonoItem::GlobalAsm(asm) => write!(f, "{asm:?}"),
        }
    }
}

impl From<CollectedNode> for Node {
    fn from(value: CollectedNode) -> Self {
        Node(value.0.item)
    }
}
