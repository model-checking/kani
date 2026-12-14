// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Global transformation pass that injects checks that catch delayed UB caused by uninitialized memory.

use std::collections::HashMap;
use std::collections::HashSet;

use crate::args::ExtraChecks;
use crate::kani_middle::attributes::fn_marker;
use crate::kani_middle::kani_functions::{KaniFunction, KaniIntrinsic};
use crate::kani_middle::{
    points_to::{MemLoc, PointsToGraph, run_points_to_analysis},
    reachability::CallGraph,
    transform::{
        BodyTransformation, GlobalPass, TransformationResult, body::CheckType,
        check_uninit::UninitInstrumenter, instance_body,
    },
};
use crate::kani_queries::QueryDb;
use initial_target_visitor::{AnalysisTarget, InitialTargetVisitor};
use instrumentation_visitor::InstrumentationVisitor;
use rustc_middle::ty::{InstanceKind::Shim, ShimKind, TyCtxt};
use rustc_mir_dataflow::JoinSemiLattice;
use rustc_public::{
    mir::MirVisitor,
    mir::mono::{Instance, InstanceKind, MonoItem},
    rustc_internal,
    ty::FnDef,
};
use rustc_session::config::OutputType;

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
        let mut modified = false;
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

            let mut uncovered = HashSet::new();
            if !transformer.uninit_fn_ptr_calls.is_empty() {
                // Points-to skips implicit drops, intrinsic fallbacks, and the calls added to
                // contract registration helpers and automatic harnesses by MIR transformations.
                let mut pending = Vec::new();
                for &instance in &instances {
                    if instance.kind == InstanceKind::Intrinsic
                        || matches!(
                            rustc_internal::internal(tcx, instance).def,
                            Shim(
                                ShimKind::AsyncDropGlue(..)
                                    | ShimKind::AsyncDropGlueCtor(..)
                                    | ShimKind::DropGlue(..)
                                    | ShimKind::FutureDropPoll(..)
                            )
                        )
                        || matches!(
                            fn_marker(instance.def).as_deref(),
                            Some("kani_register_contract" | "kani_register_loop_contract")
                        )
                    {
                        pending.push(MonoItem::Fn(instance));
                    }
                }
                for item in starting_items {
                    if matches!(item, MonoItem::Fn(instance) if KaniFunction::try_from(*instance)
                        == Ok(KaniFunction::Intrinsic(KaniIntrinsic::AutomaticHarness)))
                    {
                        pending.push(item.clone());
                    }
                }
                while let Some(item) = pending.pop() {
                    if uncovered.insert(item.clone()) {
                        pending.extend(call_graph.successors(&item).cloned());
                    }
                }
            }

            // Instrument each instance based on the final targets we found.
            for instance in instances {
                let uncovered_calls = transformer
                    .uninit_fn_ptr_calls
                    .get(&instance)
                    .filter(|_| uncovered.contains(&MonoItem::Fn(instance)))
                    .cloned();
                // Retrieve the body with all local instrumentation passes applied.
                let body = transformer.body(tcx, instance);
                // Instrument for delayed UB.
                let target_finder = InstrumentationVisitor::new(
                    &global_points_to_graph,
                    &analysis_targets,
                    uncovered_calls.as_ref(),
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
