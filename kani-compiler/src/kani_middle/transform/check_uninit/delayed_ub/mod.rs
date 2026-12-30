// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Global pass that initializes static storage and checks for delayed UB from uninitialized memory.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::args::ExtraChecks;
use crate::kani_middle::kani_functions::{KaniFunction, KaniModel};
use crate::kani_middle::{
    attributes::fn_marker,
    points_to::{MemLoc, PointsToGraph, run_points_to_analysis},
    reachability::CallGraph,
    transform::{
        BodyTransformation, GlobalPass, TransformationResult,
        body::{CheckType, InsertPosition, MutableBody, SourceInstruction},
        check_uninit::{PointeeInfo, UninitInstrumenter, relevant_instruction::MemoryInitOp},
        instance_body,
    },
};
use crate::kani_queries::QueryDb;
use initial_target_visitor::{AnalysisTarget, InitialTargetVisitor};
use instrumentation_visitor::InstrumentationVisitor;
use rustc_abi::Size;
use rustc_middle::{
    mir::{
        Const, ConstValue,
        interpret::{GlobalAlloc, InitChunk, Pointer, Scalar, alloc_range},
    },
    ty::{Ty, TyCtxt},
};
use rustc_mir_dataflow::JoinSemiLattice;
use rustc_public::{
    abi::FieldsShape,
    mir::mono::{Instance, MonoItem},
    mir::{ConstOperand, MirVisitor, Operand, TerminatorKind},
    rustc_internal,
    ty::{FnDef, UintTy},
};
use rustc_session::output::OutputType;

mod initial_target_visitor;
mod instrumentation_visitor;

#[derive(Debug, Clone)]
pub struct DelayedUbPass {
    pub safety_check_type: CheckType,
    pub unsupported_check_type: CheckType,
    pub mem_init_fn_cache: HashMap<KaniFunction, FnDef>,
}

impl DelayedUbPass {
    pub fn new(
        safety_check_type: CheckType,
        unsupported_check_type: CheckType,
        queries: &QueryDb,
    ) -> Self {
        Self {
            safety_check_type,
            unsupported_check_type,
            mem_init_fn_cache: queries.kani_functions().clone(),
        }
    }

    /// Seed the shadow state as the setup function returns, after it has selected the
    /// tracked byte. Doing this on each access would undo writes to mutable statics.
    fn initialize_statics(
        &mut self,
        tcx: TyCtxt,
        call_graph: &CallGraph,
        instances: &[Instance],
        transformer: &mut BodyTransformation,
    ) -> bool {
        let Some(&setup) = instances.iter().find(|&&instance| {
            matches!(
                KaniFunction::try_from(instance),
                Ok(KaniFunction::Model(KaniModel::InitializeMemoryInitializationState))
            )
        }) else {
            return false;
        };

        let chunks = static_init_chunks(tcx, call_graph);
        if chunks.is_empty() {
            return false;
        }

        let mut body = MutableBody::from(transformer.body(tcx, setup));
        let mut instrumenter = UninitInstrumenter {
            safety_check_type: self.safety_check_type.clone(),
            unsupported_check_type: self.unsupported_check_type.clone(),
            mem_init_fn_cache: &mut self.mem_init_fn_cache,
        };
        for bb in 0..body.blocks().len() {
            if !matches!(body.blocks()[bb].terminator.kind, TerminatorKind::Return) {
                continue;
            }
            let mut source = SourceInstruction::Terminator { bb };
            let span = source.span(body.blocks());
            for chunk in &chunks {
                let ty = Ty::new_array(tcx, tcx.types.u8, chunk.mask.len() as u64);
                let ptr = Scalar::from_pointer(chunk.ptr, &tcx);
                let address = Const::Val(ConstValue::Scalar(ptr), Ty::new_imm_ptr(tcx, ty));
                let operation = MemoryInitOp::SetSliceChunk {
                    operand: Operand::Constant(ConstOperand {
                        span,
                        user_ty: None,
                        const_: rustc_internal::stable(address),
                    }),
                    count: body.new_uint_operand(chunk.count.into(), UintTy::Usize, span),
                    position: InsertPosition::Before,
                    value: true,
                };
                let info = PointeeInfo::with_mask(rustc_internal::stable(ty), chunk.mask.clone());
                instrumenter.build_set(&mut body, &mut source, operation, info);
            }
        }
        transformer.cache.insert(setup, TransformationResult(body.into(), true));
        true
    }
}

/// A region whose byte initialization mask repeats `count` times.
struct StaticInitChunk {
    ptr: Pointer,
    mask: Vec<bool>,
    count: u64,
}

/// A pointer in a static initializer may be the only path to its target (#5457).
/// Follow provenance to cover anonymous allocations too, visiting each allocation once.
fn static_init_chunks(tcx: TyCtxt, call_graph: &CallGraph) -> Vec<StaticInitChunk> {
    // Visit named statics first so that we know their array lengths even if another
    // static also points to them.
    let mut pending = VecDeque::new();
    for def in call_graph.statics(tcx) {
        // The verifier's own shadow state holds no user data.
        if matches!(
            fn_marker(def).as_deref(),
            Some("KaniMemoryInitializationState" | "KaniUntypedWriteState")
        ) {
            continue;
        }
        let id = tcx.reserve_and_set_static_alloc(rustc_internal::internal(tcx, def));
        let count = match def.ty().layout().map(|layout| layout.shape().fields) {
            Ok(FieldsShape::Array { count, .. }) => count,
            _ => 1,
        };
        pending.push_back((id, count));
    }
    let mut seen = HashSet::new();
    let mut chunks = vec![];
    while let Some((id, count)) = pending.pop_front() {
        if !seen.insert(id) {
            continue;
        }
        let alloc = match tcx.global_alloc(id) {
            GlobalAlloc::Static(def) if !tcx.is_foreign_item(def) => {
                let Ok(alloc) = tcx.eval_static_initializer(def) else { continue };
                alloc
            }
            GlobalAlloc::Memory(alloc) => alloc,
            _ => continue,
        }
        .inner();
        pending.extend(alloc.provenance().ptrs().values().map(|p| (p.alloc_id(), 1)));
        let full = alloc_range(Size::ZERO, alloc.size());
        let init = alloc.init_mask();
        // For long padded arrays, prefer one mask over a separate update per element.
        // Limit its length to the element count to avoid large MIR constants. Check
        // every element: MaybeUninit elements can have different initialization states.
        let stride = alloc.size().bytes().checked_div(count).unwrap_or(0);
        if count > 1 && stride > 0 && stride <= count && init.is_range_initialized(full).is_err() {
            let mask: Vec<_> = (0..stride).map(|i| init.get(Size::from_bytes(i))).collect();
            if (stride..alloc.size().bytes())
                .all(|i| init.get(Size::from_bytes(i)) == mask[(i % stride) as usize])
            {
                chunks.push(StaticInitChunk { ptr: Pointer::from(id), mask, count });
                continue;
            }
        }
        for chunk in init.range_as_init_chunks(full) {
            if let InitChunk::Init(range) = chunk {
                chunks.push(StaticInitChunk {
                    ptr: Pointer::new(id.into(), range.start),
                    mask: vec![true],
                    count: (range.end - range.start).bytes(),
                });
            }
        }
    }
    chunks
}

impl GlobalPass for DelayedUbPass {
    fn is_enabled(&self, query_db: &QueryDb) -> bool {
        let args = query_db.args();
        args.ub_check.contains(&ExtraChecks::Uninit)
    }

    fn transform(
        &mut self,
        tcx: TyCtxt,
        call_graph: &CallGraph,
        starting_items: &[MonoItem],
        instances: Vec<Instance>,
        transformer: &mut BodyTransformation,
    ) -> bool {
        let mut modified = self.initialize_statics(tcx, call_graph, &instances, transformer);
        // Collect all analysis targets (pointers to places reading and writing from which should be
        // tracked).
        let targets: HashSet<_> = instances
            .iter()
            .flat_map(|instance| {
                let body = instance_body(tcx, *instance).unwrap();
                let mut visitor = InitialTargetVisitor::new(body.clone());
                visitor.visit_body(&body);
                // Convert all places into the format of aliasing graph for later comparison.
                visitor.into_targets().into_iter().map(move |analysis_target| match analysis_target
                {
                    AnalysisTarget::Place(place) => {
                        MemLoc::from_stable_stack_allocation(*instance, place, tcx)
                    }
                    AnalysisTarget::Static(static_def) => {
                        MemLoc::from_stable_static_allocation(static_def, tcx)
                    }
                })
            })
            .collect();

        // Only perform this analysis if there is something to analyze.
        if !targets.is_empty() {
            let mut analysis_targets = HashSet::new();
            let mut global_points_to_graph = PointsToGraph::empty();
            // Analyze aliasing for every harness.
            for entry_item in starting_items {
                // Convert each entry function into instance, if possible.
                let entry_fn = match entry_item {
                    MonoItem::Fn(instance) => Some(*instance),
                    MonoItem::Static(static_def) => {
                        let instance: Instance = (*static_def).into();
                        instance.has_body().then_some(instance)
                    }
                    MonoItem::GlobalAsm(_) => None,
                };
                if let Some(instance) = entry_fn {
                    let body = instance_body(tcx, instance).unwrap();
                    let results = run_points_to_analysis(&body, tcx, instance, call_graph);
                    global_points_to_graph.join(&results);
                }
            }

            // Since analysis targets are *pointers*, need to get its successors for instrumentation.
            analysis_targets.extend(global_points_to_graph.successors(&targets));

            // If we are generating MIR, generate the points-to graph as well.
            if tcx.sess.opts.output_types.contains_key(&OutputType::Mir) {
                global_points_to_graph.dump("points-to.dot");
            }

            // Instrument each instance based on the final targets we found.
            for instance in instances {
                // Retrieve the body with all local instrumentation passes applied.
                let body = transformer.body(tcx, instance);
                // Instrument for delayed UB.
                let target_finder = InstrumentationVisitor::new(
                    &global_points_to_graph,
                    &analysis_targets,
                    instance,
                    tcx,
                );
                let (instrumentation_added, body) = UninitInstrumenter::run(
                    body,
                    instance,
                    self.safety_check_type.clone(),
                    self.unsupported_check_type.clone(),
                    &mut self.mem_init_fn_cache,
                    target_finder,
                );
                // If some instrumentation has been performed, update the cached body in the local transformer.
                if instrumentation_added {
                    modified = true;
                    transformer.cache.entry(instance).and_modify(|transformation_result| {
                        *transformation_result = TransformationResult(body, true);
                    });
                }
            }
        }
        modified
    }
}
