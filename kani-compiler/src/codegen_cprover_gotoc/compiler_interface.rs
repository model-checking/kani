// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! This file contains the code necessary to interface with the compiler backend

use crate::args::{ExtraChecks, ReachabilityType};
use crate::codegen_cprover_gotoc::context::MinimalGotocCtx;
use crate::codegen_cprover_gotoc::utils::file_writing_pool::{FileDataToWrite, ThreadPool};
use crate::codegen_cprover_gotoc::{GotocCtx, clear_codegen_cache, context};
use crate::kani_middle::analysis;
use crate::kani_middle::attributes::KaniAttributes;
use crate::kani_middle::check_reachable_items;
use crate::kani_middle::codegen_order::{MostReachableItems, order_harnesses};
use crate::kani_middle::codegen_units::{CodegenUnit, CodegenUnits};
use crate::kani_middle::kani_functions::KaniFunction;
use crate::kani_middle::provide;
use crate::kani_middle::reachability::{
    CallGraph, Reach, collect_reachable_items, filter_crate_items,
};
use crate::kani_middle::target::required_target_features;
use crate::kani_middle::transform::{BodyTransformation, GlobalPasses};
use crate::kani_queries::QUERY_DB;
use cbmc::goto_program::Location;
use cbmc::{InternedString, MachineModel};
use cbmc::{RoundingMode, WithInterner};
use kani_metadata::artifact::convert_type;
use kani_metadata::{ArtifactType, HarnessMetadata, KaniMetadata, UnsupportedFeature};
use kani_metadata::{AssignsContract, CompilerArtifactStub};
use rustc_abi::{Align, Endian};
use rustc_codegen_ssa::back::archive::{
    ArArchiveBuilder, ArchiveBuilder, ArchiveBuilderBuilder, DEFAULT_OBJECT_READER,
};
use rustc_codegen_ssa::back::link::link_binary;
use rustc_codegen_ssa::traits::CodegenBackend;
use rustc_codegen_ssa::{CompiledModules, CrateInfo, TargetConfig};
use rustc_data_structures::fx::FxHashMap;
use rustc_data_structures::unord::UnordSet;
use rustc_hir::def_id::{DefId as InternalDefId, LOCAL_CRATE};
use rustc_metadata::EncodedMetadata;
use rustc_middle::dep_graph::IncrCompSession;
use rustc_middle::ty::TyCtxt;
use rustc_middle::util::Providers;
use rustc_public::CrateDef;
use rustc_public::mir::mono::{Instance, InstanceKind, MonoItem};
use rustc_public::rustc_internal;
use rustc_public::ty::FnDef;
use rustc_session::config::OutputFilenames;
use rustc_session::output::OutputType;
use rustc_session::output::out_filename;
use rustc_session::{CodegenBackendInit, EarlySession, Session};
use rustc_structures::CrateType;
use rustc_target::spec::{Arch, Os, PanicStrategy, TargetTuple};
use std::any::Any;
use std::cmp::min;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;
use std::fs::File;
use std::io::BufWriter;
use std::num::NonZero;
use std::path::Path;
use std::thread::available_parallelism;
use std::time::Instant;
use tracing::{debug, info};

/// The maximum amount of threads it would be useful to have in the file-exporting thread pool.
///
/// This is constrained by the speed at which the single main compiler thread can codegen goto files for export. Right now,
/// it can generate code for ~2 harnesses in the time it takes 1 to be exported. Thus, using any more than 4 threads for exporting
/// would just increase contention on the shared work queue.
const MAX_SENSIBLE_FILE_EXPORT_THREADS: usize = 4;

pub type UnsupportedConstructs = FxHashMap<InternedString, Vec<Location>>;

pub struct GotocCodegenBackend {}

impl GotocCodegenBackend {
    pub fn new() -> Self {
        GotocCodegenBackend {}
    }

    /// Generate code that is reachable from the given starting points.
    ///
    /// Invariant: iff `check_contract.is_some()` then `return.2.is_some()`
    #[allow(clippy::too_many_arguments)]
    fn codegen_items<'tcx>(
        &self,
        tcx: TyCtxt<'tcx>,
        starting_items: &[MonoItem],
        symtab_goto: &Path,
        machine_model: &MachineModel,
        check_contract: Option<InternalDefId>,
        mut global_passes: GlobalPasses,
        transformer: &mut BodyTransformation,
        kani_functions: &HashMap<KaniFunction, FnDef>,
        thread_pool: &ThreadPool,
    ) -> (MinimalGotocCtx, Vec<MonoItem>, Option<AssignsContract>) {
        // This runs reachability analysis before global passes are applied.
        //
        // Alternatively, we could run reachability only once after the global passes are applied
        // and resolve the necessary dependencies inside the passes on the fly. This, however, has a
        // disadvantage of not having a precomputed call graph for the global passes to use. The
        // call graph could be used, for example, in resolving function pointer or vtable calls for
        // global passes that need this.
        let (mut items, call_graph) = with_timer(
            || collect_reachable_items(tcx, transformer, starting_items),
            "codegen reachability analysis",
        );

        // The instance of the function under contract verification whose check the harness
        // runs (see `check_contract_instance`).
        let checked_instance = check_contract
            .and_then(|def_id| check_contract_instance(tcx, starting_items, &call_graph, def_id));

        // Retrieve all instances from the currently codegened items.
        let instances = items
            .iter()
            .filter_map(|item| match item {
                MonoItem::Fn(instance) => Some(*instance),
                MonoItem::Static(static_def) => {
                    let instance: Instance = (*static_def).into();
                    instance.has_body().then_some(instance)
                }
                MonoItem::GlobalAsm(_) => None,
            })
            .collect();

        // Apply all transformation passes, including global passes.
        let any_pass_modified = global_passes.run_global_passes(
            transformer,
            tcx,
            starting_items,
            instances,
            call_graph,
        );

        // Re-collect reachable items after global transformations were applied. This is necessary
        // since global pass could add extra calls to instrumentation.
        if any_pass_modified {
            (items, _) = with_timer(
                || collect_reachable_items(tcx, transformer, starting_items),
                "codegen reachability analysis (second pass)",
            );
        }

        // Follow rustc naming convention (cx is abbrev for context).
        // https://rustc-dev-guide.rust-lang.org/conventions.html#naming-conventions
        let mut gcx = QUERY_DB.with(|db| {
            GotocCtx::new(tcx, db.borrow().clone(), machine_model, transformer, kani_functions)
        });
        gcx.enforced_contract_instance = checked_instance;
        check_reachable_items(gcx.tcx, &gcx.queries, &items);

        let contract_info = with_timer(
            || {
                // we first declare all items
                for item in &items {
                    match *item {
                        MonoItem::Fn(instance) => {
                            gcx.call_with_panic_debug_info(
                                |ctx| ctx.declare_function(instance),
                                move || format!("declare_function: {}", instance.name()),
                                instance.def,
                            );
                        }
                        MonoItem::Static(def) => {
                            gcx.call_with_panic_debug_info(
                                |ctx| ctx.declare_static(def),
                                move || format!("declare_static: {}", def.name()),
                                def,
                            );
                        }
                        MonoItem::GlobalAsm(_) => {} // Ignore this. We have already warned about it.
                    }
                }

                // then we move on to codegen
                for item in &items {
                    match *item {
                        MonoItem::Fn(instance) => {
                            gcx.call_with_panic_debug_info(
                                |ctx| ctx.codegen_function(instance),
                                move || {
                                    format!(
                                        "codegen_function: {}\n{}",
                                        instance.name(),
                                        instance.mangled_name()
                                    )
                                },
                                instance.def,
                            );
                        }
                        MonoItem::Static(def) => {
                            gcx.call_with_panic_debug_info(
                                |ctx| ctx.codegen_static(def),
                                move || format!("codegen_static: {}", def.name()),
                                def,
                            );
                        }
                        MonoItem::GlobalAsm(_) => {} // We have already warned above
                    }
                }

                checked_instance.map(|instance| gcx.handle_check_contract(instance))
            },
            "codegen",
        );

        // Map from name to prettyName for all symbols
        let pretty_name_map: BTreeMap<InternedString, Option<InternedString>> =
            BTreeMap::from_iter(gcx.symbol_table.iter().map(|(k, s)| (*k, s.pretty_name)));

        // Map MIR types to GotoC types
        let type_map: BTreeMap<InternedString, InternedString> =
            BTreeMap::from_iter(gcx.type_map.iter().map(|(k, v)| (*k, v.to_string().into())));

        // Get the vtable function pointer restrictions if requested
        let vtable_restrictions = if gcx.vtable_ctx.emit_vtable_restrictions {
            Some(gcx.vtable_ctx.get_virtual_function_restrictions())
        } else {
            None
        };

        // Post-pass: define the check of the calls through function pointers in clause code, now
        // that every foreign function that the harness takes as a pointer is known.
        gcx.define_clause_fn_ptr_check();

        // Post-pass: inline remaining function calls in quantifier bodies.
        // build_quantifier_predicate handles checked arithmetic (StatementExpression
        // flattening, overflow simplification), but user-defined function calls
        // (e.g., comp(x, y)) require this post-pass because the called functions
        // may not be in the symbol table when the quantifier hook runs.
        gcx.handle_quantifiers();

        // Split ownership of the context so that the majority of fields can be saved to our results,
        // but the symbol table can be passed to the thread that handles exporting.
        let (min_gcx, symbol_table) = gcx.split();

        // No output should be generated if user selected no_codegen.
        if !tcx.sess.opts.unstable_opts.no_codegen && tcx.sess.opts.output_types.should_codegen() {
            let pretty = QUERY_DB.with(|db| db.borrow().args().output_pretty_json);

            // Save all the data needed to write this goto file
            // so another thread can handle it in parallel.
            let new_file_data = FileDataToWrite {
                symtab_goto: symtab_goto.to_path_buf(),
                symbol_table,
                vtable_restrictions,
                type_map,
                pretty_name_map,
                pretty,
            };

            // Package the file data with a copy of the string interner used to generate it.
            let file_data_with_interner = WithInterner::new_with_current(new_file_data);

            // Send everything to the thread pool for handling and move on.
            thread_pool.send_work(file_data_with_interner).unwrap();
        }

        (min_gcx, items, contract_info)
    }

    /// Determines the number of threads to add to the pool for goto binary exporting.
    fn thread_pool_size(known_num_harnesses: Option<usize>) -> usize {
        // Default to the available parallelism if # of threads isn't specified.
        let mut max_total_threads = available_parallelism().map(NonZero::get).unwrap_or(1);

        // If we know the # of harnesses upfront, cap the number of total threads at that.
        // Multiple threads can't work on exporting the same harness, so any threads
        // more than the # of harnesses cannot possibly provide an additional benefit.
        if let Some(num_harnesses) = known_num_harnesses {
            max_total_threads = min(max_total_threads, num_harnesses);
        }

        // One thread will be the main compiler thread, and we shouldn't have more than the max that would make sense.
        min(max_total_threads.saturating_sub(1), MAX_SENSIBLE_FILE_EXPORT_THREADS)
    }

    /// Given a harness, return the DefId of its target if it's a contract harness.
    /// For manual harnesses, extract it from the #[proof_for_contract] attribute.
    /// For automatic harnesses, extract the target from the harness's GenericArgs.
    fn target_if_contract_harness(
        &self,
        tcx: TyCtxt,
        harness: &Instance,
        is_automatic_harness: bool,
    ) -> Option<FnDef> {
        if is_automatic_harness {
            let kind = harness.args().0[0].expect_ty().kind();
            let (fn_to_verify_def, _) = kind.fn_def().unwrap();
            let attrs = KaniAttributes::for_def_id(tcx, fn_to_verify_def.def_id());
            if attrs.has_contract() { Some(fn_to_verify_def) } else { None }
        } else {
            let harness_attrs = KaniAttributes::for_def_id(tcx, harness.def.def_id());
            harness_attrs.interpret_for_contract_attribute()
        }
    }
}

impl CodegenBackend for GotocCodegenBackend {
    fn provide(&self, providers: &mut Providers) {
        QUERY_DB.with(|db| provide::provide(providers, &db.borrow()));
    }

    fn print_version(&self) {
        println!("Kani-goto version: {}", env!("CARGO_PKG_VERSION"));
    }

    fn name(&self) -> &'static str {
        "kani-cprover"
    }

    fn init(&mut self, sess: &EarlySession) -> (CodegenBackendInit, TargetConfig) {
        let target_features = required_target_features(sess);
        let has_reliable_f128 = true;
        let has_reliable_f16 = true;

        let target_config = TargetConfig {
            // As of nightly-2026-08-21 the separate stable/unstable `Vec<Symbol>` feature lists
            // are a single `UnordSet`, so there is no longer an unstable list to populate.
            rust_target_features: UnordSet::from_iter(target_features),
            has_reliable_f16,
            has_reliable_f16_math: has_reliable_f16,
            // CBMC has no bfloat16 type, so `f16b` is not supported.
            has_reliable_f16b: false,
            has_reliable_f128,
            has_reliable_f128_math: has_reliable_f128,
        };
        (CodegenBackendInit::default(), target_config)
    }

    fn target_cpu(&self, sess: &Session) -> String {
        match sess.opts.cg.target_cpu {
            Some(ref name) => name,
            None => sess.target.cpu.as_ref(),
        }
        .to_owned()
    }

    fn codegen_crate<'tcx>(&self, tcx: TyCtxt<'tcx>) -> Box<dyn Any> {
        let ret_val = rustc_internal::run(tcx, || {
            super::utils::init();

            // Any changes to queries from this point on is just related to caching information
            // needed for generating code to the given crate.
            // The cached information must not outlive the stable-mir `run` scope.
            // See [QueryDb::kani_functions] for more information.
            let queries = QUERY_DB.with(|db| db.borrow().clone());

            check_target(tcx.sess);
            check_options(tcx.sess);
            if queries.args().reachability_analysis != ReachabilityType::None
                && queries.kani_functions().is_empty()
            {
                if rustc_public::find_crates("std").is_empty()
                    && rustc_public::find_crates("kani").is_empty()
                {
                    // Special error for when not importing kani and using #[no_std].
                    // See here for more info: https://github.com/model-checking/kani/issues/3906#issuecomment-2932687768.
                    tcx.sess.dcx().struct_err(
                        "Failed to detect Kani functions."
                    ).with_help(
                        "This project seems to be using #[no_std] but does not import Kani. \
                        Try adding `crate extern kani` to the crate root to explicitly import Kani."
                    )
                    .emit();
                } else {
                    tcx.sess.dcx().struct_err(
                        "Failed to detect Kani functions. Please check your installation is correct."
                    ).emit();
                }
            }

            // Codegen all items that need to be processed according to the selected reachability mode:
            //
            // - Harnesses: Generate one model per local harnesses (marked with `kani::proof` attribute).
            // - Tests: Generate one model per test harnesses.
            // - PubFns: Generate code for all reachable logic starting from the local public functions.
            // - None: Don't generate code. This is used to compile dependencies.
            let base_filepath = tcx.output_filenames(()).path(OutputType::Object);
            let base_filename = base_filepath.as_path();
            let reachability = queries.args().reachability_analysis;
            let mut results = GotoCodegenResults::new(tcx, reachability);

            // If reachability is None, just return early as we'll do no codegen.
            if reachability == ReachabilityType::None {
                return codegen_results();
            }

            // The functions of the Kani library, looked up once for the crate. The thread-local
            // `QUERY_DB` does not cache them, so each `GotocCtx` would otherwise look them up
            // again (see `QueryDb::kani_functions`).
            let kani_functions = queries.kani_functions();

            // Create an empty thread pool. We will set the size later once we
            // concretely know the # of harnesses we need to analyze.
            let mut export_thread_pool = ThreadPool::empty();

            match reachability {
                ReachabilityType::AllFns | ReachabilityType::Harnesses => {
                    let mut units = CodegenUnits::new(&queries, tcx);
                    let mut modifies_instances = vec![];
                    let mut loop_contracts_instances = vec![];

                    // We know the # of harnesses here, so provide them to the thread_pool size calculation.
                    let num_harnesses: usize = units.iter().map(|unit| unit.harnesses.len()).sum();
                    export_thread_pool.add_workers(Self::thread_pool_size(Some(num_harnesses)));

                    let template_passes = GlobalPasses::new(&queries, tcx);
                    let check_uninit = queries.args().ub_check.contains(&ExtraChecks::Uninit);

                    // Cross-crate collecting of all items that are reachable from the crate harnesses.
                    for unit in units.iter() {
                        // Cache local transformations for the codegen unit's contract and stub configuration.
                        let mut shared_unit_transformer =
                            BodyTransformation::new(&queries, tcx, unit);

                        // Codegen the harnesses expected to generate the most code first, so their
                        // (slow) goto-file export runs on a worker thread while the main thread
                        // keeps codegening the rest, rather than stalling on them at the end of
                        // compilation. Reachability run here to rate the harnesses also warms the
                        // body cache used by each harness's transformer for codegen. See
                        // `kani_middle::codegen_order`.
                        //
                        // Only worth the extra reachability pass when there are export workers to
                        // overlap with; without them exports happen synchronously on this thread,
                        // so ordering cannot hide any latency and would only add compile time.
                        let ordered_harnesses = if export_thread_pool.has_workers() {
                            order_harnesses::<MostReachableItems>(
                                &unit.harnesses,
                                tcx,
                                &mut shared_unit_transformer,
                            )
                        } else {
                            unit.harnesses.iter().collect()
                        };

                        for harness in ordered_harnesses {
                            clear_codegen_cache();
                            // Delayed uninitialized-memory checks use harness-specific targets.
                            // Keep their transformed bodies in a harness-local transformer.
                            let mut harness_transformer;
                            let transformer = if check_uninit {
                                harness_transformer = shared_unit_transformer.clone();
                                &mut harness_transformer
                            } else {
                                &mut shared_unit_transformer
                            };

                            let model_path = units.harness_model_path(*harness).unwrap();
                            let is_automatic_harness = units.is_automatic_harness(harness);
                            let contract_metadata =
                                self.target_if_contract_harness(tcx, harness, is_automatic_harness);
                            let (min_gcx, items, contract_info) = self.codegen_items(
                                tcx,
                                &[MonoItem::Fn(*harness)],
                                model_path,
                                &results.machine_model,
                                contract_metadata
                                    .map(|def| rustc_internal::internal(tcx, def.def_id())),
                                template_passes.clone(),
                                transformer,
                                kani_functions,
                                &export_thread_pool,
                            );
                            if min_gcx.has_loop_contracts {
                                loop_contracts_instances.push(*harness);
                            }
                            results.extend(min_gcx, items, None);
                            if let Some(assigns_contract) = contract_info {
                                modifies_instances.push((*harness, assigns_contract));
                            }
                        }
                    }
                    units.store_modifies(&modifies_instances);
                    units.store_loop_contracts(&loop_contracts_instances);
                    units.write_metadata(&queries, tcx);
                }
                ReachabilityType::None => unreachable!(),
                ReachabilityType::PubFns => {
                    let unit = CodegenUnit::default();

                    // Here, we don't know up front how many harnesses we will have to analyze, so pass None.
                    export_thread_pool.add_workers(Self::thread_pool_size(None));

                    let mut transformer = BodyTransformation::new(&queries, tcx, &unit);
                    let main_instance = rustc_public::entry_fn()
                        .map(|main_fn| Instance::try_from(main_fn).unwrap());
                    let local_reachable = filter_crate_items(tcx, |_, instance| {
                        let def_id = rustc_internal::internal(tcx, instance.def.def_id());
                        Some(instance) == main_instance || tcx.is_reachable_non_generic(def_id)
                    })
                    .into_iter()
                    .map(MonoItem::Fn)
                    .collect::<Vec<_>>();
                    let model_path = base_filename.with_extension(ArtifactType::SymTabGoto);
                    let (gcx, items, contract_info) = self.codegen_items(
                        tcx,
                        &local_reachable,
                        &model_path,
                        &results.machine_model,
                        Default::default(),
                        GlobalPasses::new(&queries, tcx),
                        &mut transformer,
                        kani_functions,
                        &export_thread_pool,
                    );
                    assert!(contract_info.is_none());
                    results.extend(gcx, items, None);
                }
            }

            // Join all the worker threads in the pool to ensure all goto files have been written before
            // moving on to verification.
            export_thread_pool.join_all();

            if reachability != ReachabilityType::None {
                // Print compilation report.
                results.print_report(tcx);

                if reachability != ReachabilityType::Harnesses
                    && reachability != ReachabilityType::AllFns
                {
                    // In a workspace, cargo seems to be using the same file prefix to build a crate that is
                    // a package lib and also a dependency of another package.
                    // To avoid overriding the metadata for its verification, we skip this step when
                    // reachability is None, even because there is nothing to record.
                    write_file(
                        base_filename,
                        ArtifactType::Metadata,
                        &results.generate_metadata(),
                        queries.args().output_pretty_json,
                    );
                }
            }
            codegen_results()
        });
        ret_val.unwrap()
    }

    fn join_codegen(
        &self,
        ongoing_codegen: Box<dyn Any>,
        _sess: &Session,
        _incr_comp_session: Option<&mut IncrCompSession>,
    ) -> Box<dyn Any> {
        // Kani has no LTO to wait for: pass the modules on to `perform_lto`.
        ongoing_codegen
    }

    fn perform_lto(
        &self,
        pending_lto: Box<dyn Any>,
        _sess: &Session,
        _incr_comp_session: Option<&mut IncrCompSession>,
        _crate_info: &CrateInfo,
    ) -> CompiledModules {
        match pending_lto.downcast::<CompiledModules>() {
            Ok(val) => *val,
            Err(val) => panic!("unexpected error: {:?}", (*val).type_id()),
        }
    }

    /// Emit output files during the link stage if it was requested.
    ///
    /// We need to emit `rlib` files normally if requested. Cargo expects these in some
    /// circumstances and sends them to subsequent builds with `-L`.
    ///
    /// For other crate types, we stub the file requested by writing the
    /// path of the `kani-metadata.json` file so `kani-driver` can safely find the latest metadata.
    /// See <https://github.com/model-checking/kani/issues/2234> for more details.
    fn link(
        &self,
        sess: &Session,
        compiled_modules: CompiledModules,
        crate_info: CrateInfo,
        rustc_metadata: EncodedMetadata,
        outputs: &OutputFilenames,
    ) {
        let requested_crate_types = crate_info.crate_types.clone();
        let local_crate_name = crate_info.local_crate_name;
        // Create the rlib if one was requested.
        if requested_crate_types.contains(&CrateType::Rlib) {
            link_binary(
                sess,
                &ArArchiveBuilderBuilder,
                compiled_modules,
                crate_info,
                rustc_metadata,
                outputs,
                self.name(),
            );
        }

        // But override all the other outputs.
        // Note: Do this after `link_binary` call, since it may write to the object files
        // and override the json we are creating.
        for crate_type in &requested_crate_types {
            let out_fname = out_filename(sess, *crate_type, outputs, local_crate_name);
            let out_path = out_fname.as_path();
            debug!(?crate_type, ?out_path, "link");
            if *crate_type != CrateType::Rlib {
                // Write the location of the kani metadata file in the requested compiler output file.
                let base_filepath = outputs.path(OutputType::Object);
                let base_filename = base_filepath.as_path();
                let content_stub = CompilerArtifactStub {
                    metadata_path: base_filename.with_extension(ArtifactType::Metadata),
                };
                let out_file = File::create(out_path).unwrap();
                serde_json::to_writer(out_file, &content_stub).unwrap();
            }
        }
    }
}

struct ArArchiveBuilderBuilder;

impl ArchiveBuilderBuilder for ArArchiveBuilderBuilder {
    fn new_archive_builder<'a>(&self, sess: &'a Session) -> Box<dyn ArchiveBuilder + 'a> {
        Box::new(ArArchiveBuilder::new(sess, &DEFAULT_OBJECT_READER))
    }
}

/// The rustc target tuples Kani can verify for, exactly as `rustc --target` spells them. Each one
/// needs a CBMC machine model in `new_machine_model` and its features in
/// `required_target_features`.
const SUPPORTED_TARGETS: [&str; 5] = [
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
    "riscv64gc-unknown-linux-gnu",
    "x86_64-apple-darwin",
    "aarch64-apple-darwin",
];

/// The instance of the function under contract verification `def_id` whose contract a harness
/// checks, i.e., the instance whose `modifies` wrapper the contract instrumentation enforces.
///
/// The check of the function under contract verification starts at the first call to any of
/// its instances (see `kani::internal::contract_check_mode`), and calls to other instances made
/// during the check run inside it, where the instrumentation checks their writes against the
/// frame of the checked instance. So the instances whose check a harness may run are the ones it
/// reaches without going through an instance of the function. The instrumentation enforces the
/// frame of one function per harness.
///
/// Kani picks the instance on the call graph of the harness, before it knows which instance the
/// harness checks at run time. It enforces the instance that the harness reaches by the fewest
/// edges, then the first by name (see `CallGraph::first_reached`), so that the choice is the same
/// on every run. The graph counts code that does not run, such as a branch that the harness rules
/// out or a function pointer that it never calls. It leaves out most of the code of the functions
/// that the harness replaces with `stub_verified`: their original body never runs, and a call in
/// their clauses cannot start a check. The call graph has no positions, so the rule is approximate.
/// The code of such a function is the function and every item defined inside it, including the
/// closures, functions and types that the user writes in a clause. From that code, the search
/// follows the direct calls to Kani functions (such as `kani::any` and `write_any`), to shims (such
/// as drop glue) and to its own items, wherever they are, also in a clause or in the original body.
/// It does not follow its other direct calls, or what they reach through direct calls. It follows
/// every function pointer and trait object, but the same rule applies to the calls of an item
/// defined inside the verified stub. Both approximations can only make the pick wrong: a false
/// failure, never a false pass (#5350). If no instance is left, it uses all of them.
///
/// Codegen passes the result to `contract_check_mode` (see
/// `GotocCtx::enforced_contract_instance`), which fails verification at run time when a check
/// starts on another instance, or when a second check starts. So the pick never makes a harness
/// pass. But if it is not the instance that the harness checks, the harness fails, even if that
/// instance respects its frame (see #5350). Kani warns if the whole call graph, including the code
/// that the pick leaves out, reaches more than one instance.
///
/// The run-time check also covers the calls that the call graph misses. The call graph has the
/// edge to a function pointer or a trait object where it is created, so it misses an instance
/// that the harness reaches through a pointer or an object that the checked instance returns,
/// and calls after the first check ended. It also does not link an `extern` declaration to the
/// Rust function that defines it, so the first check at run time can be of another instance.
///
/// Returns `None` if the harness does not reach the function, which `check_reachable_items`
/// reports.
fn check_contract_instance(
    tcx: TyCtxt,
    starting_items: &[MonoItem],
    call_graph: &CallGraph,
    def_id: InternalDefId,
) -> Option<Instance> {
    let is_target = |item: &MonoItem| {
        matches!(item, MonoItem::Fn(instance)
            if rustc_internal::internal(tcx, instance.def.def_id()) == def_id)
    };
    let harness = starting_items
        .iter()
        .find_map(|item| if let MonoItem::Fn(instance) = item { Some(*instance) } else { None })
        .expect("a contract harness is a function");
    let verified_stubs: Vec<InternalDefId> = KaniAttributes::for_instance(tcx, harness)
        .interpret_stub_verified_attribute()
        .into_iter()
        .map(|stub| rustc_internal::internal(tcx, stub.def_id()))
        .collect();
    // The code of a verified stub: the function itself, and the closures and items that it
    // defines, such as its contract closures.
    let in_verified_stub = |item: &MonoItem| {
        let MonoItem::Fn(instance) = item else { return false };
        let mut def = Some(rustc_internal::internal(tcx, instance.def.def_id()));
        while let Some(id) = def {
            if verified_stubs.contains(&id) {
                return true;
            }
            def = tcx.opt_parent(id);
        }
        false
    };
    // A call that a verified stub makes outside its contract clauses: a shim, such as the drop
    // glue of an argument, a Kani function, such as `kani::any` for its return value or
    // `write_any` for its `modifies` targets, or its own contract closures and helpers.
    let runs_outside_clauses = |item: &MonoItem| {
        let MonoItem::Fn(instance) = item else { return true };
        instance.kind == InstanceKind::Shim
            || KaniFunction::try_from(*instance).is_ok()
            || in_verified_stub(item)
    };
    let reach = |from: &MonoItem, how: Reach, to: &MonoItem, direct: bool| match how {
        // A function pointer or a trait object can be called later, in live code.
        _ if !direct => Reach::Live,
        Reach::ClauseOnly => Reach::ClauseOnly,
        Reach::Live if !in_verified_stub(from) || runs_outside_clauses(to) => Reach::Live,
        // A call in a contract clause, or in the original body, which never runs.
        Reach::Live => Reach::ClauseOnly,
    };
    let instances = |items: Vec<MonoItem>| -> Vec<Instance> {
        items
            .into_iter()
            .filter_map(
                |item| if let MonoItem::Fn(instance) = item { Some(instance) } else { None },
            )
            .collect()
    };
    let all =
        instances(call_graph.first_reached(starting_items, is_target, |_, _, _, _| Reach::Live));
    let ranked = instances(call_graph.first_reached(starting_items, is_target, reach));
    let enforced = *ranked.first().or(all.first())?;
    if all.len() <= 1 {
        return Some(enforced);
    }
    let fn_name = tcx.def_path_str(def_id);
    let names =
        all.iter().map(|instance| format!("`{}`", instance.trimmed_name())).collect::<Vec<_>>();
    tcx.dcx()
        .struct_span_warn(
            rustc_internal::internal(tcx, harness.def.span()),
            format!(
                "the harness `{}` may check the contract of more than one instance of \
                 `{fn_name}`: {}",
                harness.trimmed_name(),
                names.join(", ")
            ),
        )
        .with_note(format!(
            "Kani enforces the `modifies` clause (the frame) of only one instance of `{fn_name}` \
             in a harness: `{}`, the nearest one on its call graph. A check of another instance \
             fails verification, even if that instance respects its frame. See \
             https://model-checking.github.io/kani/reference/experimental/contracts.html#generic-functions",
            enforced.trimmed_name()
        ))
        .with_help(format!(
            "check each instance of `{fn_name}` in a harness that does not mention any other \
             instance of `{fn_name}`"
        ))
        .emit();
    Some(enforced)
}

fn check_target(session: &Session) {
    // `new_machine_model` in this file builds a CBMC machine model only for the targets
    // in `SUPPORTED_TARGETS`, and `required_target_features` hardcodes their features, so the
    // session must be one of those built-in targets exactly. The tuple names the built-in spec,
    // which already tells apart targets that share an LLVM target, such as
    // `riscv64gc-unknown-linux-gnu`, `riscv64a23-unknown-linux-gnu` and `riscv64-wrs-vxworks`.
    //
    // A target JSON file is refused even when its name matches: rustc names it after the file
    // stem, so `riscv64gc-unknown-linux-gnu.json` would pass a name check with whatever data
    // layout and features the file sets. An exact comparison of the `features` string used to
    // guard against both cases, and broke whenever rustc respelled that string.
    let supported = match &session.opts.target_triple {
        TargetTuple::TargetTuple(tuple) => SUPPORTED_TARGETS.contains(&tuple.as_str()),
        TargetTuple::TargetJson { .. } => false,
    };
    if !supported {
        let err_msg = format!(
            "Kani requires the target platform to be `x86_64-unknown-linux-gnu`, \
            `aarch64-unknown-linux-gnu`, `riscv64gc-unknown-linux-gnu`, `x86_64-apple-darwin` \
            or `aarch64-apple-darwin`, but it is `{}` (LLVM target `{}`)",
            session.opts.target_triple.tuple(),
            session.target.llvm_target
        );
        session.dcx().err(err_msg);
    }

    session.dcx().abort_if_errors();
}

fn check_options(session: &Session) {
    // The requirements for `min_global_align` and `endian` are needed to build
    // a valid CBMC machine model in function `machine_model_from_session` from
    // src/kani-compiler/src/codegen_cprover_gotoc/context/goto_ctx.rs
    match session.target.options.min_global_align {
        Some(Align::ONE) => (),
        Some(align) => {
            let err_msg = format!(
                "Kani requires the target architecture option `min_global_align` to be 1, but it is {}.",
                align.bytes()
            );
            session.dcx().err(err_msg);
        }
        _ => (),
    }

    if session.target.options.endian != Endian::Little {
        session.dcx().err("Kani requires the target architecture option `endian` to be `little`.");
    }

    if !session.overflow_checks() {
        session.dcx().err("Kani requires overflow checks in order to provide a sound analysis.");
    }

    if session.panic_strategy() != PanicStrategy::Abort {
        session.dcx().err(
            "Kani can only handle abort panic strategy (-C panic=abort). See for more details \
        https://github.com/model-checking/kani/issues/692",
        );
    }

    session.dcx().abort_if_errors();
}

/// Return a struct that contains information about the codegen results as expected by `rustc`.
///
/// Kani produces no object files, so the module lists are empty. `rustc` now builds the `CrateInfo`
/// itself and passes it to `codegen_crate` and `link`, so there is nothing crate-specific to report
/// here.
fn codegen_results() -> Box<dyn Any> {
    Box::new(CompiledModules { modules: vec![], allocator_module: None })
}

pub fn write_file<T>(base_path: &Path, file_type: ArtifactType, source: &T, pretty: bool)
where
    T: serde::Serialize,
{
    let filename = convert_type(base_path, ArtifactType::SymTabGoto, file_type);
    debug!(?filename, "write_json");
    let out_file = File::create(&filename).unwrap();
    let writer = BufWriter::new(out_file);
    if pretty {
        serde_json::to_writer_pretty(writer, &source).unwrap();
    } else {
        serde_json::to_writer(writer, &source).unwrap();
    }
}

struct GotoCodegenResults {
    reachability: ReachabilityType,
    harnesses: Vec<HarnessMetadata>,
    unsupported_constructs: UnsupportedConstructs,
    concurrent_constructs: UnsupportedConstructs,
    items: Vec<MonoItem>,
    crate_name: InternedString,
    machine_model: MachineModel,
}

impl GotoCodegenResults {
    pub fn new(tcx: TyCtxt, reachability: ReachabilityType) -> Self {
        GotoCodegenResults {
            reachability,
            harnesses: vec![],
            unsupported_constructs: UnsupportedConstructs::default(),
            concurrent_constructs: UnsupportedConstructs::default(),
            items: vec![],
            crate_name: tcx.crate_name(LOCAL_CRATE).as_str().into(),
            machine_model: new_machine_model(tcx.sess),
        }
    }
    /// Method that generates `KaniMetadata` from the given compilation results.
    pub fn generate_metadata(&self) -> KaniMetadata {
        // Maps the goto-context "unsupported features" data into the KaniMetadata "unsupported features" format.
        // TODO: Do we really need different formats??
        let unsupported_features = self
            .unsupported_constructs
            .iter()
            .map(|(construct, location)| UnsupportedFeature {
                feature: construct.to_string(),
                locations: location
                    .iter()
                    .map(|l| {
                        // We likely (and should) have no instances of
                        // calling `codegen_unimplemented` without file/line.
                        // So while we map out of `Option` here, we expect them to always be `Some`
                        kani_metadata::Location {
                            filename: l.filename().unwrap_or_default(),
                            start_line: l.start_line().unwrap_or_default(),
                        }
                    })
                    .collect(),
            })
            .collect();
        let (proofs, tests) = if self.reachability == ReachabilityType::Harnesses {
            (self.harnesses.clone(), vec![])
        } else {
            (vec![], self.harnesses.clone())
        };
        KaniMetadata {
            crate_name: self.crate_name.to_string(),
            proof_harnesses: proofs,
            unsupported_features,
            test_harnesses: tests,
            // We don't collect the contracts metadata because the FunctionWithContractPass
            // removes any contracts logic for ReachabilityType::PubFns,
            // which is the only ReachabilityType under which the compiler calls this function.
            contracted_functions: vec![],
            autoharness_md: None,
        }
    }

    fn extend(
        &mut self,
        min_gcx: context::MinimalGotocCtx,
        items: Vec<MonoItem>,
        metadata: Option<HarnessMetadata>,
    ) {
        let mut items = items;
        self.harnesses.extend(metadata);
        self.concurrent_constructs.extend(min_gcx.concurrent_constructs);
        self.unsupported_constructs.extend(min_gcx.unsupported_constructs);
        self.items.append(&mut items);
    }

    /// Prints a report at the end of the compilation.
    fn print_report(&self, tcx: TyCtxt) {
        // Print all unsupported constructs.
        if !self.unsupported_constructs.is_empty() {
            // Sort alphabetically.
            let unsupported: BTreeMap<String, &Vec<Location>> = self
                .unsupported_constructs
                .iter()
                .map(|(key, val)| (key.map(|s| String::from(s)), val))
                .collect();
            let mut msg = String::from("Found the following unsupported constructs:\n");
            unsupported.iter().for_each(|(construct, locations)| {
                writeln!(&mut msg, "    - {construct} ({})", locations.len()).unwrap();
            });
            msg += "\nVerification will fail if one or more of these constructs is reachable.";
            msg += "\nSee https://model-checking.github.io/kani/rust-feature-support.html for more \
            details.";
            tcx.dcx().warn(msg);
        }

        if !self.concurrent_constructs.is_empty() {
            let mut msg = String::from(
                "Kani currently does not support concurrency. The following constructs will be treated \
                as sequential operations:\n",
            );
            for (construct, locations) in self.concurrent_constructs.iter() {
                writeln!(&mut msg, "    - {construct} ({})", locations.len()).unwrap();
            }
            tcx.dcx().warn(msg);
        }

        // Print some compilation stats.
        if tracing::enabled!(tracing::Level::INFO) {
            analysis::print_stats(&self.items);
        }
    }
}

/// Builds a machine model which is required by CBMC
fn new_machine_model(sess: &Session) -> MachineModel {
    // The model assumes a `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`,
    // `riscv64gc-unknown-linux-gnu`, `x86_64-apple-darwin` or `aarch64-apple-darwin` platform.
    // We check the target platform in function
    // `check_target` from src/kani-compiler/src/codegen_cprover_gotoc/compiler_interface.rs
    // and error if it is not any of the ones we expect.
    let architecture = &sess.target.arch;
    let os = &sess.target.os;
    let pointer_width = sess.target.pointer_width.into();

    // The model assumes the following values for session options:
    //   * `min_global_align`: 1
    //   * `endian`: `Endian::Little`
    //
    // We check these options in function `check_options` from
    // src/kani-compiler/src/codegen_cprover_gotoc/compiler_interface.rs
    // and error if their values are not the ones we expect.
    let alignment = sess.target.options.min_global_align.map_or(1, |align| align.bytes());
    let is_big_endian = match sess.target.options.endian {
        Endian::Little => false,
        Endian::Big => true,
    };
    machine_model_for(architecture, os, pointer_width, alignment, is_big_endian)
}

/// The machine model for `architecture` and `os`, with the values `new_machine_model` reads from
/// the session passed in.
fn machine_model_for(
    architecture: &Arch,
    os: &Os,
    pointer_width: u64,
    alignment: u64,
    is_big_endian: bool,
) -> MachineModel {
    // The values below cannot be obtained from the session so they are
    // hardcoded using standard ones for the supported platforms
    // see /tools/sizeofs/main.cpp.
    // For reference, the definition in CBMC:
    //https://github.com/diffblue/cbmc/blob/develop/src/util/config.cpp
    match architecture {
        Arch::X86_64 => {
            let bool_width = 8;
            let char_is_unsigned = false;
            let char_width = 8;
            let double_width = 64;
            let float_width = 32;
            let int_width = 32;
            let long_double_width = 128;
            let long_int_width = 64;
            let long_long_int_width = 64;
            let short_int_width = 16;
            let single_width = 32;
            let wchar_t_is_unsigned = false;
            let wchar_t_width = 32;

            MachineModel {
                architecture: match architecture {
                    Arch::X86_64 => "x86_64".to_string(),
                    Arch::AArch64 => "aarch64".to_string(),
                    _ => panic!("Unsupported architecture: {:?}", architecture),
                },
                alignment,
                bool_width,
                char_is_unsigned,
                char_width,
                double_width,
                float_width,
                int_width,
                is_big_endian,
                long_double_width,
                long_int_width,
                long_long_int_width,
                memory_operand_size: int_width / 8,
                null_is_zero: true,
                pointer_width,
                rounding_mode: RoundingMode::ToNearest,
                short_int_width,
                single_width,
                wchar_t_is_unsigned,
                wchar_t_width,
                word_size: int_width,
            }
        }
        Arch::AArch64 => {
            let bool_width = 8;
            // `char` is unsigned on aarch64 except on Windows and Apple targets, as in
            // `core::ffi::c_char` (library/core/src/ffi/primitives.rs) and the AAPCS64.
            // https://github.com/ARM-software/abi-aa/blob/2024Q3/aapcs64/aapcs64.rst#arm-c-and-c-language-mappings
            // https://developer.arm.com/documentation/dui0491/i/Compiler-Command-line-Options/--signed-chars----unsigned-chars
            // https://www.arm.linux.org.uk/docs/faqs/signedchar.php
            // https://developer.apple.com/documentation/xcode/writing-arm64-code-for-apple-platforms
            let char_is_unsigned = !matches!(
                os,
                Os::IOs | Os::MacOs | Os::TvOs | Os::VisionOs | Os::WatchOs | Os::Windows
            );
            let char_width = 8;
            let double_width = 64;
            let float_width = 32;
            let int_width = 32;
            let long_double_width = match os {
                Os::Linux => 128,
                _ => 64,
            };
            let long_int_width = 64;
            let long_long_int_width = 64;
            let short_int_width = 16;
            let single_width = 32;
            // https://developer.apple.com/documentation/xcode/writing-arm64-code-for-apple-platforms
            let wchar_t_is_unsigned = matches!(os, Os::Linux);
            let wchar_t_width = 32;

            MachineModel {
                // CBMC calls it arm64, not aarch64
                architecture: "arm64".to_string(),
                alignment,
                bool_width,
                char_is_unsigned,
                char_width,
                double_width,
                float_width,
                int_width,
                is_big_endian,
                long_double_width,
                long_int_width,
                long_long_int_width,
                memory_operand_size: int_width / 8,
                null_is_zero: true,
                pointer_width,
                rounding_mode: RoundingMode::ToNearest,
                short_int_width,
                single_width,
                wchar_t_is_unsigned,
                wchar_t_width,
                word_size: int_width,
            }
        }
        Arch::RiscV64 => {
            // The RISC-V psABI's LP64D data model, which is also what CBMC's
            // `set_arch_spec_riscv64` assumes: `char` is unsigned, `wchar_t` is a signed `int`,
            // and `long double` is IEEE binary128.
            // https://github.com/riscv-non-isa/riscv-elf-psabi-doc/blob/master/riscv-cc.adoc
            let bool_width = 8;
            let char_is_unsigned = true;
            let char_width = 8;
            let double_width = 64;
            let float_width = 32;
            let int_width = 32;
            let long_double_width = 128;
            let long_int_width = 64;
            let long_long_int_width = 64;
            let short_int_width = 16;
            let single_width = 32;
            let wchar_t_is_unsigned = false;
            let wchar_t_width = 32;

            MachineModel {
                architecture: "riscv64".to_string(),
                alignment,
                bool_width,
                char_is_unsigned,
                char_width,
                double_width,
                float_width,
                int_width,
                is_big_endian,
                long_double_width,
                long_int_width,
                long_long_int_width,
                memory_operand_size: int_width / 8,
                null_is_zero: true,
                pointer_width,
                rounding_mode: RoundingMode::ToNearest,
                short_int_width,
                single_width,
                wchar_t_is_unsigned,
                wchar_t_width,
                word_size: int_width,
            }
        }
        _ => {
            panic!("Unsupported architecture: {architecture}");
        }
    }
}

/// Execute the provided function and measure the clock time it took for its execution.
/// Log the time with the given description.
pub fn with_timer<T, F>(func: F, description: &str) -> T
where
    F: FnOnce() -> T,
{
    let start = Instant::now();
    let ret = func();
    let elapsed = start.elapsed();
    info!("Finished {description} in {}s", elapsed.as_secs_f32());
    ret
}

#[cfg(test)]
mod tests {
    use super::machine_model_for;
    use rustc_target::spec::{Arch, Os};

    /// `char` on aarch64 follows `core::ffi::c_char`: unsigned, except on Windows and Apple
    /// targets.
    #[test]
    fn arm64_char_signedness_follows_the_os() {
        let char_is_unsigned =
            |os: &Os| machine_model_for(&Arch::AArch64, os, 64, 1, false).char_is_unsigned;
        for os in [Os::Linux, Os::Android, Os::FreeBsd, Os::None] {
            assert!(char_is_unsigned(&os), "{os:?}");
        }
        for os in [Os::MacOs, Os::IOs, Os::TvOs, Os::WatchOs, Os::VisionOs, Os::Windows] {
            assert!(!char_is_unsigned(&os), "{os:?}");
        }
    }
}
