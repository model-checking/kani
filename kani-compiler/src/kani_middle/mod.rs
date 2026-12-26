// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
//! This module contains code that are backend agnostic. For example, MIR analysis
//! and transformations.

use std::collections::HashSet;

use crate::kani_queries::QueryDb;
use rustc_data_structures::fx::{FxHashMap, FxHashSet};
use rustc_hir::{def::DefKind, def_id::DefId as InternalDefId, def_id::LOCAL_CRATE};
use rustc_middle::ty::{TyCtxt, TypingEnv, tls};
use rustc_public::mir::mono::{Instance, MonoItem};
use rustc_public::mir::{Body, LocalDecl, Mutability, Rvalue, TerminatorKind};
use rustc_public::rustc_internal;
use rustc_public::ty::{
    AdtDef, AdtKind, FnDef, GenericArgKind, GenericArgs, PolyFnSig, RigidTy, Span as SpanStable,
    Ty, TyConst, TyKind,
};
use rustc_public::visitor::{Visitable, Visitor as TyVisitor};
use rustc_public::{CrateDef, CrateDefType, DefId, local_crate};
use std::ops::ControlFlow;

use self::attributes::KaniAttributes;
use self::kani_functions::KaniModel;
use strum_macros::EnumIter;

/// Report a compilation error, as rustc does, for each local of `body` whose type is too big
/// for the target architecture, e.g. `[usize; usize::MAX]`, or the state of an `async fn` that
/// holds one (https://github.com/model-checking/kani/issues/4840,
/// https://github.com/model-checking/kani/issues/4842).
///
/// Call this when a body is loaded, before any pass looks at it: the passes and codegen unwrap
/// the layouts of locals.
pub fn check_locals_fit_target(tcx: TyCtxt, body: &Body) {
    let mut found = false;
    for local in body.locals() {
        let ty = rustc_internal::internal(tcx, local.ty);
        if let Err(rustc_middle::ty::layout::LayoutError::SizeOverflow(_)) =
            tcx.layout_of(rustc_middle::ty::TypingEnv::fully_monomorphized().as_query_input(ty))
        {
            // Point at the definition of a coroutine or closure, as rustc does: the local may
            // be in a body that Kani generates, such as an automatic harness.
            let span = match ty.kind() {
                rustc_middle::ty::Coroutine(def_id, _) | rustc_middle::ty::Closure(def_id, _) => {
                    tcx.def_span(def_id)
                }
                _ => rustc_internal::internal(tcx, local.span),
            };
            tcx.dcx()
                .struct_span_err(
                    span,
                    format!("values of the type `{ty}` are too big for the target architecture"),
                )
                .emit();
            found = true;
        }
    }
    if found {
        tcx.dcx().abort_if_errors();
    }
}

/// Return an item's name for user-facing output and CBMC symbol pretty-names.
///
/// [`Instance::name`] returns the item's absolute path. As of
/// rust-lang/rust#149401 that path includes the crate name for *local* items
/// too (e.g. `my_crate::my_fn` instead of `my_fn`). Kani's user-facing output
/// ("Checking harness ...", "Verification failed for - ...") and the CBMC
/// symbol pretty-names ("in function ...") historically used the crate-relative
/// form, and tests and users rely on it, so strip the local crate prefix.
/// Non-local items (e.g. `std::...`) keep their fully-qualified names.
pub fn readable_name(instance: Instance) -> String {
    strip_local_crate_prefix(instance.name())
}

/// If `ty` is `NonNull<T>`, return `T`.
///
/// `NonNull<T>` is `repr(transparent)` over a single field holding a `*const T`, so it holds
/// exactly the same address. That field is a bare `*const T` up to nightly-2026-04-01 and a
/// `pattern_type!(*const T is !null)` afterwards, so reaching the pointer can take more than one
/// projection. The Rust allocation shims (`__rust_dealloc`, `__rust_realloc`) took their pointer
/// arguments as `*mut u8` until nightly-2026-03-21 and as `NonNull<u8>` afterwards, so code that
/// reasons about those arguments as pointers has to see through the wrapper.
pub fn nonnull_pointee(ty: Ty) -> Option<Ty> {
    let TyKind::RigidTy(RigidTy::Adt(def, args)) = ty.kind() else { return None };
    if !matches!(def.name().as_str(), "core::ptr::NonNull" | "std::ptr::NonNull") {
        return None;
    }
    args.0.first().and_then(|arg| match arg {
        GenericArgKind::Type(ty) => Some(*ty),
        _ => None,
    })
}

/// The type of the value of `rvalue`, in a body with the local declarations `locals`.
///
/// Use this instead of [`Rvalue::ty`]. For a [`Rvalue::ThreadLocalRef`], that method returns the
/// type of the static, but the value is a pointer to the static.
pub fn rvalue_ty(rvalue: &Rvalue, locals: &[LocalDecl]) -> Ty {
    if let Rvalue::ThreadLocalRef(item) = rvalue {
        return tls::with(|tcx| {
            let def_id = rustc_internal::internal(tcx, item.0);
            rustc_internal::stable(tcx.static_ptr_ty(def_id, TypingEnv::fully_monomorphized()))
        });
    }
    rvalue.ty(locals).unwrap()
}

/// Strip the local crate name from an absolute item path; see
/// [`kani_metadata::strip_crate_prefix`] for the rules. `tools/scanner` uses the
/// same function, so its CSVs and `kani list` agree on names.
pub fn strip_local_crate_prefix(name: String) -> String {
    kani_metadata::strip_crate_prefix(&name, &local_crate().name)
}

pub mod abi;
pub mod adt_names;
pub mod analysis;
pub mod attributes;
pub mod codegen_order;
pub mod codegen_units;
pub mod coercion;
mod intrinsics;
pub mod kani_functions;
pub mod metadata;
pub mod mined_invariants;
pub mod points_to;
pub mod provide;
pub mod reachability;
pub mod resolve;
pub mod stubbing;
pub mod target;
pub mod transform;

/// Check that all crate items are supported and there's no misconfiguration.
/// This method will exhaustively print any error / warning and it will abort at the end if any
/// error was found.
pub fn check_crate_items(tcx: TyCtxt, ignore_asm: bool) {
    let krate = tcx.crate_name(LOCAL_CRATE);
    let mut all_stub_verified_targets = FxHashMap::default();
    let mut all_contract_targets = HashSet::new();

    let crate_items = tcx.hir_crate_items(());
    let methods = crate_items.impl_items().map(|item| item.owner_id.def_id.to_def_id());
    let trait_methods = crate_items.trait_items().map(|item| item.owner_id.def_id.to_def_id());
    for def_id in methods.chain(trait_methods) {
        KaniAttributes::for_item(tcx, def_id).check_deprecated_attributes();
    }

    for item in tcx.hir_free_items() {
        let def_id = item.owner_id.def_id.to_def_id();
        let attributes = KaniAttributes::for_item(tcx, def_id);
        attributes.check_deprecated_attributes();
        let (stub_verified_targets, contract_targets) = attributes.check_attributes();
        all_stub_verified_targets.extend(stub_verified_targets);
        all_contract_targets.extend(contract_targets);

        if tcx.def_kind(def_id) == DefKind::GlobalAsm {
            if !ignore_asm {
                let error_msg = format!(
                    "Crate {krate} contains global ASM, which is not supported by Kani. Rerun with \
                    `-Z unstable-options --ignore-global-asm` to suppress this error \
                    (**Verification results may be impacted**).",
                );
                tcx.dcx().err(error_msg);
            } else {
                tcx.dcx().warn(format!(
                    "Ignoring global ASM in crate {krate}. Verification results may be impacted.",
                ));
            }
        }
    }

    report_duplicate_kani_functions(tcx);

    // Validate that all stub_verified targets have corresponding proof_for_contract harnesses
    for (stub_verified_target, span) in all_stub_verified_targets {
        if !all_contract_targets.contains(&stub_verified_target) {
            tcx.dcx().struct_span_err(
                span,
                format!(
                    "stub verified target `{}` does not have a corresponding `#[proof_for_contract]` harness",
                    strip_local_crate_prefix(stub_verified_target.name())
                ),
            ).with_help("verified stubs are meant to be sound abstractions for a function's behavior, so Kani enforces that proofs exist for the stub's contract")
            .emit();
        }
    }

    tcx.dcx().abort_if_errors();
}

/// Report the functions of the Kani library that have the same `kanitool::fn_marker` as another
/// one (see [`kani_functions::duplicate_kani_functions`]). It runs for every crate that Kani
/// compiles, and checks the crate when it holds the Kani library: the Kani library itself, or
/// `core` when Kani verifies the standard library.
fn report_duplicate_kani_functions(tcx: TyCtxt) {
    for (first, other) in kani_functions::duplicate_kani_functions() {
        let marker = attributes::fn_marker(other).unwrap_or_default();
        tcx.dcx()
            .struct_span_err(
                rustc_internal::internal(tcx, other.span()),
                format!(
                    "`{}` and `{}` both have the Kani marker `kanitool::fn_marker = \"{marker}\"`",
                    first.name(),
                    other.name()
                ),
            )
            .with_span_note(
                rustc_internal::internal(tcx, first.span()),
                format!("`{}` is defined here", first.name()),
            )
            .with_note(
                "Kani applies each of its hooks, models and intrinsics to one function, so a second \
                 function with the same marker would take it from the function of the Kani \
                 library",
            )
            .with_help("remove the `kanitool::fn_marker` attribute, which is internal to Kani")
            .emit();
    }
}

/// The body of `instance`, or `None` if it has none; aborts with a diagnostic if it contains an
/// explicit tail call (`become`).
///
/// Stable `rustc_public::mir::TerminatorKind` has no `TailCall` variant, so converting a body that
/// contains one hits `unimplemented!()` inside the toolchain and aborts the compilation, c.f.
/// <https://github.com/model-checking/kani/issues/5131>. The feature is incomplete; report every
/// such terminator and abort once. Leave the call unmodeled: an ordinary `Call` would keep the
/// caller's frame live, which disagrees with `become`.
///
/// Use this instead of `instance.body()` wherever the body may belong to user code. Where an
/// unsupported body should be ignored rather than reported (heuristics, eligibility checks), use
/// [body_without_tail_calls] or [has_explicit_tail_call].
pub fn checked_body(tcx: TyCtxt, instance: Instance) -> Option<Body> {
    // `has_body` is about the item: compiler-generated shims have no item body, but
    // `instance.body()` still builds one for them, and they never contain `become`.
    if instance.has_body() {
        report_tail_calls(tcx, tail_call_spans(tcx, internal_body_kind(tcx, instance)));
    }
    instance.body()
}

/// [checked_body] for a function definition, as loaded by `FnDef::body()`.
pub fn checked_fn_def_body(tcx: TyCtxt, def: FnDef) -> Option<Body> {
    if !def.has_body() {
        return None;
    }
    let def_id = rustc_internal::internal(tcx, def.def_id());
    report_tail_calls(tcx, tail_call_spans(tcx, rustc_middle::ty::InstanceKind::Item(def_id)));
    def.body()
}

/// The body of `instance`, or `None` if it has none or contains an explicit tail call. Unlike
/// [checked_body], this reports nothing.
pub fn body_without_tail_calls(tcx: TyCtxt, instance: Instance) -> Option<Body> {
    if has_explicit_tail_call(tcx, instance) {
        return None;
    }
    instance.body()
}

/// Whether `instance` has a body containing an explicit tail call (`become`), which
/// `instance.body()` cannot convert. See [checked_body].
pub fn has_explicit_tail_call(tcx: TyCtxt, instance: Instance) -> bool {
    instance.has_body() && !tail_call_spans(tcx, internal_body_kind(tcx, instance)).is_empty()
}

/// The internal instance whose MIR `rustc_public_bridge`'s `BodyBuilder` converts for `instance`.
/// It loads an intrinsic's fallback body as the item, and `instance_mir` rejects
/// `InstanceKind::Intrinsic`.
fn internal_body_kind<'tcx>(
    tcx: TyCtxt<'tcx>,
    instance: Instance,
) -> rustc_middle::ty::InstanceKind<'tcx> {
    use rustc_middle::ty::InstanceKind;
    match rustc_internal::internal(tcx, instance).def {
        InstanceKind::Intrinsic(def_id) => InstanceKind::Item(def_id),
        InstanceKind::Item(def_id) => InstanceKind::Item(def_id),
        InstanceKind::LlvmIntrinsic(def_id) => InstanceKind::LlvmIntrinsic(def_id),
        InstanceKind::Shim(kind) => InstanceKind::Shim(kind),
        InstanceKind::Virtual(def_id, idx) => InstanceKind::Virtual(def_id, idx),
    }
}

/// Spans of the explicit tail calls in the internal MIR for `def`, the body that the conversion
/// to `rustc_public` would panic on.
fn tail_call_spans<'tcx>(
    tcx: TyCtxt<'tcx>,
    def: rustc_middle::ty::InstanceKind<'tcx>,
) -> Vec<rustc_span::Span> {
    tcx.instance_mir(def)
        .basic_blocks
        .iter()
        .filter_map(|bb| match &bb.terminator.kind {
            rustc_middle::mir::TerminatorKind::TailCall { fn_span, .. } => Some(*fn_span),
            _ => None,
        })
        .collect()
}

fn report_tail_calls(tcx: TyCtxt, spans: Vec<rustc_span::Span>) {
    if spans.is_empty() {
        return;
    }
    for span in spans {
        tcx.dcx()
            .struct_span_err(span, "explicit tail calls (`become`) are not supported by Kani")
            .with_note("see https://github.com/model-checking/kani/issues/5131")
            .emit();
    }
    tcx.dcx().abort_if_errors();
}

/// Whether `instance` is a C-variadic function whose calling convention is not the C one, e.g.
/// `unsafe extern "sysv64" fn(_: ...)`.
///
/// `rustc_public` only models C-variadics under `CanonAbi::C`: asking such an instance for its
/// stable ABI trips an assertion inside the conversion and aborts the compilation, c.f.
/// <https://github.com/model-checking/kani/issues/4817>. Callers use this to report the function as
/// unsupported instead.
///
/// The check reads the *internal* ABI because that is exact about the calling convention: the
/// `extern` string is not, since `extern "system"` and `extern "cdecl"` canonicalize differently
/// per target (`rustc_target::spec::abi_map`).
pub fn is_unsupported_variadic(tcx: TyCtxt, instance: Instance) -> bool {
    use rustc_middle::ty::TypingEnv;
    // Almost no instance is variadic, so check the (stable) signature before the ABI query.
    if !instance.ty().kind().fn_sig().is_some_and(|sig| sig.value.c_variadic) {
        return false;
    }
    let internal_instance = rustc_internal::internal(tcx, instance);
    let Ok(fn_abi) = tcx.fn_abi_of_instance(
        TypingEnv::fully_monomorphized()
            .as_query_input((internal_instance, rustc_middle::ty::List::empty())),
    ) else {
        return false;
    };
    abi_is_unsupported_variadic(fn_abi)
}

/// The same check for a call through a function pointer, which has a signature but no instance.
pub fn is_unsupported_variadic_fn_ptr(tcx: TyCtxt, fn_sig: PolyFnSig) -> bool {
    use rustc_middle::ty::TypingEnv;
    if !fn_sig.value.c_variadic {
        return false;
    }
    let internal_sig = rustc_internal::internal(tcx, fn_sig);
    let Ok(fn_abi) = tcx.fn_abi_of_fn_ptr(
        TypingEnv::fully_monomorphized()
            .as_query_input((internal_sig, rustc_middle::ty::List::empty())),
    ) else {
        return false;
    };
    abi_is_unsupported_variadic(fn_abi)
}

fn abi_is_unsupported_variadic(
    fn_abi: &rustc_target::callconv::FnAbi<'_, rustc_middle::ty::Ty<'_>>,
) -> bool {
    fn_abi.c_variadic && !matches!(fn_abi.conv, rustc_abi::CanonAbi::C)
}

/// Whether `def` is `core::fmt::Formatter`.
///
/// Shared by the eligibility check and the harness generation, so they cannot disagree.
pub fn is_formatter(tcx: TyCtxt, def: AdtDef) -> bool {
    tcx.get_diagnostic_item(rustc_span::Symbol::intern("Formatter"))
        == Some(rustc_internal::internal(tcx, def.def_id()))
}

/// Traverse the type definition to see if the type contains interior mutability.
///
/// See <https://doc.rust-lang.org/reference/interior-mutability.html> for more details.
pub fn is_interior_mut(tcx: TyCtxt, ty: Ty) -> bool {
    let mut visitor = FindUnsafeCell { tcx };
    visitor.visit_ty(&ty) == ControlFlow::Break(())
}

struct FindUnsafeCell<'tcx> {
    tcx: TyCtxt<'tcx>,
}

impl TyVisitor for FindUnsafeCell<'_> {
    type Break = ();
    fn visit_ty(&mut self, ty: &Ty) -> ControlFlow<Self::Break> {
        match ty.kind() {
            TyKind::RigidTy(RigidTy::Adt(def, _))
                if rustc_internal::internal(self.tcx, def).is_unsafe_cell() =>
            {
                ControlFlow::Break(())
            }
            TyKind::RigidTy(RigidTy::Ref(..) | RigidTy::RawPtr(..)) => {
                // We only care about the current memory space.
                ControlFlow::Continue(())
            }
            _ => ty.super_visit(self),
        }
    }
}

/// Check that all given items are supported and there's no misconfiguration.
/// This method will exhaustively print any error / warning and it will abort at the end if any
/// error was found.
pub fn check_reachable_items(tcx: TyCtxt, queries: &QueryDb, items: &[MonoItem]) {
    // Avoid printing the same error multiple times for different instantiations of the same item.
    let mut def_ids = HashSet::new();
    let reachable_functions: HashSet<DefId> = items
        .iter()
        .filter_map(|i| match i {
            MonoItem::Fn(instance) => Some(instance.def.def_id()),
            _ => None,
        })
        .collect();
    for item in items.iter().filter(|i| matches!(i, MonoItem::Fn(..) | MonoItem::Static(..))) {
        let def_id = match item {
            MonoItem::Fn(instance) => instance.def.def_id(),
            MonoItem::Static(def) => def.def_id(),
            MonoItem::GlobalAsm(_) => {
                unreachable!()
            }
        };
        if !def_ids.contains(&def_id) {
            let attributes = KaniAttributes::for_def_id(tcx, def_id);
            // Check if any unstable attribute was reached.
            attributes.check_unstable_features(&queries.args().unstable_features);
            // Check whether all `proof_for_contract` targets are reachable
            attributes.check_proof_for_contract_reachability(&reachable_functions);
            def_ids.insert(def_id);
        }
    }
    tcx.dcx().abort_if_errors();
}

/// Structure that represents the source location of a definition.
/// TODO: Use `InternedString` once we move it out of the cprover_bindings.
/// <https://github.com/model-checking/kani/issues/2435>
pub struct SourceLocation {
    pub filename: String,
    pub start_line: usize,
    #[allow(dead_code)]
    pub start_col: usize, // set, but not currently used in Goto output
    pub end_line: usize,
    #[allow(dead_code)]
    pub end_col: usize, // set, but not currently used in Goto output
}

impl SourceLocation {
    pub fn new(span: SpanStable) -> Self {
        let loc = span.get_lines();
        let filename = span.get_filename().to_string();
        let start_line = loc.start_line;
        let start_col = loc.start_col;
        let end_line = loc.end_line;
        let end_col = loc.end_col;
        SourceLocation { filename, start_line, start_col, end_line, end_col }
    }
}

/// Return whether `def_id` refers to a nested static allocation.
pub fn is_anon_static(tcx: TyCtxt, def_id: DefId) -> bool {
    let int_def_id = rustc_internal::internal(tcx, def_id);
    match tcx.def_kind(int_def_id) {
        rustc_hir::def::DefKind::Static { nested, .. } => nested,
        _ => false,
    }
}

/// Try to convert an internal `DefId` to a `FnDef`.
pub fn stable_fn_def(tcx: TyCtxt, def_id: InternalDefId) -> Option<FnDef> {
    if let TyKind::RigidTy(RigidTy::FnDef(def, _)) =
        rustc_internal::stable(tcx.type_of(def_id)).value.kind()
    {
        Some(def)
    } else {
        None
    }
}

/// Inspect a `kani::any<T>()` call to determine if `T: Arbitrary`
/// `kani_any_def` refers to a function that looks like:
/// ```rust
/// fn any<T: Arbitrary>() -> T {
///   T::any()
/// }
/// ```
/// So we select the terminator that calls T::kani::Arbitrary::any(), then try to resolve it to an Instance.
/// `T` implements Arbitrary iff we successfully resolve the Instance.
fn implements_arbitrary(
    ty: Ty,
    kani_any_def: FnDef,
    ty_arbitrary_cache: &mut FxHashMap<Ty, bool>,
) -> bool {
    if let Some(v) = ty_arbitrary_cache.get(&ty) {
        return *v;
    }

    if ty.kind().rigid().is_none() {
        return false;
    }

    if let TyKind::RigidTy(RigidTy::Ref(_, inner_ty, _)) = ty.kind() {
        if let TyKind::RigidTy(RigidTy::Adt(..)) = inner_ty.kind() {
            // The harness owns the referent's storage, so a top-level reference argument is
            // supported whenever its pointee is: prefer the pointee's own `Arbitrary` impl (which
            // may exist even for a type containing references), falling back to synthesizing one.
            return implements_arbitrary(inner_ty, kani_any_def, ty_arbitrary_cache)
                || can_derive_arbitrary(inner_ty, kani_any_def, ty_arbitrary_cache);
        } else {
            return implements_arbitrary(inner_ty, kani_any_def, ty_arbitrary_cache);
        }
    }

    let kani_any_body =
        Instance::resolve(kani_any_def, &GenericArgs(vec![GenericArgKind::Type(ty)]))
            .unwrap()
            .body()
            .unwrap();

    for bb in kani_any_body.blocks.iter() {
        let TerminatorKind::Call { func, .. } = &bb.terminator.kind else {
            continue;
        };
        if let TyKind::RigidTy(RigidTy::FnDef(def, args)) =
            func.ty(kani_any_body.arg_locals()).unwrap().kind()
        {
            let res = Instance::resolve(def, &args).is_ok();
            ty_arbitrary_cache.insert(ty, res);
            return res;
        }
    }
    false
}

/// Whether generating a value of `ty` (under `--constructor-args`) would use constructor-based
/// generation for some ADT reachable in `ty`'s type tree: an ADT with a private field and a
/// viable public constructor. Used to mark such harnesses "(ctor)" in reports, since their
/// verification results only cover constructor-reachable values.
pub fn uses_ctor_generation(
    tcx: TyCtxt,
    ty: Ty,
    kani_any_def: FnDef,
    assert_fns: mined_invariants::AssertFns,
    ty_arbitrary_cache: &mut FxHashMap<Ty, bool>,
    visited: &mut Vec<Ty>,
) -> bool {
    if visited.contains(&ty) || visited.len() > 32 {
        return false;
    }
    visited.push(ty);
    match ty.kind() {
        TyKind::RigidTy(RigidTy::Ref(_, inner, _)) | TyKind::RigidTy(RigidTy::RawPtr(inner, _)) => {
            uses_ctor_generation(tcx, inner, kani_any_def, assert_fns, ty_arbitrary_cache, visited)
        }
        TyKind::RigidTy(RigidTy::Array(inner, _)) | TyKind::RigidTy(RigidTy::Slice(inner)) => {
            uses_ctor_generation(tcx, inner, kani_any_def, assert_fns, ty_arbitrary_cache, visited)
        }
        TyKind::RigidTy(RigidTy::Tuple(elems)) => elems.iter().any(|elem| {
            uses_ctor_generation(tcx, *elem, kani_any_def, assert_fns, ty_arbitrary_cache, visited)
        }),
        TyKind::RigidTy(RigidTy::Adt(def, args)) => {
            // Hand-written Arbitrary implementations take precedence over ctor generation
            // in the transform (it only rewrites unresolvable kani::any calls).
            if implements_arbitrary_directly(ty, kani_any_def) {
                return false;
            }
            // Deliberately the *same* predicate the generation path uses
            // (`AutomaticArbitraryPass` tries `find_unchecked_constructor`, then
            // `find_arbitrary_constructor`), so that the "(ctor)" marker and its
            // under-approximation caveat cannot claim a constructor was used when generation
            // actually fell back to raw field synthesis.
            if def.kind() == AdtKind::Struct
                && adt_has_private_field_check(tcx, def)
                && (find_unchecked_constructor(tcx, ty, kani_any_def, ty_arbitrary_cache).is_some()
                    || find_arbitrary_constructor(tcx, ty, kani_any_def, ty_arbitrary_cache)
                        .is_some())
            {
                return true;
            }
            // Mined-invariant assumptions are heuristic filters like constructor-based
            // generation, so harnesses using them carry the same marker.
            if !mined_invariants::mine_self_assert_conjuncts(tcx, ty, assert_fns).is_empty() {
                return true;
            }
            def.variants_iter().any(|variant| {
                variant.fields().iter().any(|field| {
                    uses_ctor_generation(
                        tcx,
                        field.ty_with_args(&args),
                        kani_any_def,
                        assert_fns,
                        ty_arbitrary_cache,
                        visited,
                    )
                })
            }) || args.0.iter().any(|arg| match arg {
                GenericArgKind::Type(t) => uses_ctor_generation(
                    tcx,
                    *t,
                    kani_any_def,
                    assert_fns,
                    ty_arbitrary_cache,
                    visited,
                ),
                _ => false,
            })
        }
        _ => false,
    }
}

/// Whether the ADT has at least one non-public field (in any variant).
pub fn adt_has_private_field_check(tcx: TyCtxt, def: AdtDef) -> bool {
    let did = rustc_internal::internal(tcx, def.def_id());
    tcx.adt_def(did).all_fields().any(|field| !tcx.visibility(field.did).is_public())
}

/// Whether `ty` has a resolvable `<ty as Arbitrary>::any` (a hand-written or derived source
/// implementation), without considering compiler-side derivation. Mirrors the resolvability
/// test in `implements_arbitrary`: `kani::any::<T>` itself always resolves (it is a concrete
/// generic function); what distinguishes a source implementation is whether the `T::any()`
/// call in its body resolves.
fn implements_arbitrary_directly(ty: Ty, kani_any_def: FnDef) -> bool {
    let Ok(inst) = Instance::resolve(kani_any_def, &GenericArgs(vec![GenericArgKind::Type(ty)]))
    else {
        return false;
    };
    let Some(kani_any_body) = inst.body() else { return false };
    for bb in kani_any_body.blocks.iter() {
        let TerminatorKind::Call { func, .. } = &bb.terminator.kind else {
            continue;
        };
        if let TyKind::RigidTy(RigidTy::FnDef(def, args)) =
            func.ty(kani_any_body.arg_locals()).unwrap().kind()
        {
            return Instance::resolve(def, &args).is_ok();
        }
    }
    false
}

/// The outcome of searching for a viable public constructor for a type without an Arbitrary
/// implementation (`--constructor-args`): the constructor's instance, and how its return value
/// wraps `Self` (directly, or inside `Option`/`Result`, in which case generated harnesses
/// assume success).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CtorReturn {
    Direct,
    OptionOf,
    ResultOf,
}

/// Build a generic-argument list for the associated item that matches its full generics
/// (impl parameters + own parameters) positionally: lifetimes (which may appear anywhere,
/// e.g. first on lifetime-parameterized impls like `impl<'h> Searcher<'h>`, or as the
/// item's own early-bound lifetime like `AtomicU8::from_ptr<'a>`) get erased regions, and
/// type/const slots are filled from `adt_args` in order. Returns None if `adt_args` does
/// not fit the non-lifetime slots -- kind mismatches must be prevented up front because
/// rustc's instantiation panics on them rather than returning an error.
fn ctor_args_with_lifetimes(
    tcx: TyCtxt,
    item: rustc_span::def_id::DefId,
    adt_args: &GenericArgs,
) -> Option<GenericArgs> {
    // Collect the full parameter list: parent (impl) generics first, then the item's own.
    let mut chain = vec![tcx.generics_of(item)];
    while let Some(parent) = chain.last().unwrap().parent {
        chain.push(tcx.generics_of(parent));
    }
    let mut supplied = adt_args.0.iter().filter(|a| !matches!(a, GenericArgKind::Lifetime(_)));
    let mut args = vec![];
    for g in chain.iter().rev() {
        for p in &g.own_params {
            match p.kind {
                rustc_middle::ty::GenericParamDefKind::Lifetime => {
                    args.push(GenericArgKind::Lifetime(rustc_public::ty::Region {
                        kind: rustc_public::ty::RegionKind::ReErased,
                    }));
                }
                rustc_middle::ty::GenericParamDefKind::Type { .. } => match supplied.next() {
                    Some(a @ GenericArgKind::Type(_)) => args.push(a.clone()),
                    _ => return None,
                },
                rustc_middle::ty::GenericParamDefKind::Const { .. } => match supplied.next() {
                    Some(a @ GenericArgKind::Const(_)) => args.push(a.clone()),
                    _ => return None,
                },
            }
        }
    }
    // All supplied non-lifetime arguments must have been consumed.
    if supplied.next().is_some() {
        return None;
    }
    Some(GenericArgs(args))
}

/// True if the (stable) type still carries escaping late-bound regions, e.g. an argument
/// like `BorrowedFd<'_>` read from a skipped fn-sig binder. Such types must not reach
/// trait-solver queries (rustc panics wrapping them in a dummy binder) and are not
/// generatable anyway.
fn has_escaping_bound_vars(tcx: TyCtxt, ty: Ty) -> bool {
    use rustc_middle::ty::TypeVisitableExt;
    rustc_internal::internal(tcx, ty).has_escaping_bound_vars()
}

/// Search `ty`'s inherent impls for an assert-guarded *representation constructor*: an
/// associated function returning `Self` directly whose preconditions are stated as
/// (debug_)asserts rather than validated returns — typically `unsafe`, doc-hidden or
/// `_unchecked`-named builders exported for macro use (e.g. time's `Date::from_parts`).
/// Under `--constructor-args`, such a constructor is inlined with panic paths converted to
/// assumptions (c.f. `automatic::inline_with_assumed_panics`), so its own assertions filter
/// the nondeterministic arguments down to exactly the values the crate considers valid.
/// Visibility is irrelevant (the body is inlined, not called). Prefers more arguments over
/// fewer; ties broken by definition order.
pub fn find_unchecked_constructor(
    tcx: TyCtxt,
    ty: Ty,
    kani_any_def: FnDef,
    ty_arbitrary_cache: &mut FxHashMap<Ty, bool>,
) -> Option<Instance> {
    let TyKind::RigidTy(RigidTy::Adt(adt_def, ref adt_args)) = ty.kind() else {
        return None;
    };
    let adt_did = rustc_internal::internal(tcx, adt_def.def_id());
    let mut best: Option<(Instance, usize)> = None;
    for &impl_did in tcx.inherent_impls(adt_did) {
        for &item in tcx.associated_item_def_ids(impl_did) {
            if !tcx.def_kind(item).is_fn_like() || tcx.associated_item(item).is_method() {
                continue;
            }
            if tcx
                .generics_of(item)
                .own_params
                .iter()
                .any(|p| !matches!(p.kind, rustc_middle::ty::GenericParamDefKind::Lifetime))
            {
                continue;
            }
            let Some(ctor_def) = to_fn_def(tcx, item) else { continue };
            // For generic ADTs (e.g. deranged's RangedI32<MIN, MAX>), instantiate the
            // constructor with the ADT's own generic arguments: for inherent impls whose
            // parameters mirror the type's, this is the correct substitution; when it is
            // not, resolution fails and the constructor is skipped.
            let Some(ctor_args) = ctor_args_with_lifetimes(tcx, item, adt_args) else {
                continue;
            };
            let Ok(instance) = Instance::resolve(ctor_def, &ctor_args) else {
                continue;
            };
            if !instance.has_body() {
                continue;
            }
            let TyKind::RigidTy(RigidTy::FnDef(..)) = instance.ty().kind() else { continue };
            let Some(binder) = instance.ty().kind().fn_sig() else { continue };
            let fn_sig = binder.skip_binder();
            if fn_sig.output() != ty {
                continue;
            }
            // The unchecked-builder heuristic: unsafe, doc-hidden, or *_unchecked-named.
            let name = tcx.item_name(item).to_string();
            let is_unchecked = fn_sig.safety == rustc_public::mir::Safety::Unsafe
                || tcx.is_doc_hidden(item)
                || name.contains("unchecked");
            if !is_unchecked {
                continue;
            }
            if fn_sig.inputs().is_empty()
                || !fn_sig.inputs().iter().all(|input| {
                    !has_escaping_bound_vars(tcx, *input)
                        && implements_arbitrary(*input, kani_any_def, ty_arbitrary_cache)
                })
            {
                continue;
            }
            let n_args = fn_sig.inputs().len();
            if best.as_ref().is_none_or(|(_, best_n)| n_args > *best_n) {
                best = Some((instance, n_args));
            }
        }
    }
    best.map(|(inst, _)| inst)
}

/// Search `ty`'s inherent impls for a public associated function usable as a constructor:
/// one that returns `Self`, `Option<Self>` or `Result<Self, E>`, takes no `self` argument,
/// has no remaining generic parameters of its own, and whose every argument implements (or
/// can derive) Arbitrary. Prefer `Self` over `Option<Self>` over `Result<Self, E>` returns
/// (fewer assumptions), and among equal shapes, prefer the constructor with the most
/// arguments (heuristically the least-constrained coverage of the value space); ties are
/// broken by definition order for determinism.
pub fn find_arbitrary_constructor(
    tcx: TyCtxt,
    ty: Ty,
    kani_any_def: FnDef,
    ty_arbitrary_cache: &mut FxHashMap<Ty, bool>,
) -> Option<(Instance, CtorReturn)> {
    let TyKind::RigidTy(RigidTy::Adt(adt_def, ref adt_args)) = ty.kind() else {
        return None;
    };
    let adt_did = rustc_internal::internal(tcx, adt_def.def_id());
    let mut best: Option<(Instance, CtorReturn, usize)> = None;
    for &impl_did in tcx.inherent_impls(adt_did) {
        for &item in tcx.associated_item_def_ids(impl_did) {
            if !tcx.def_kind(item).is_fn_like() || tcx.associated_item(item).is_method() {
                continue;
            }
            if !tcx.visibility(item).is_public() {
                continue;
            }
            // Exclude doc-hidden constructors: they are de-facto internal (commonly
            // `_unchecked` variants exported for macro use that assert their preconditions
            // instead of validating, e.g. time's `Date::__from_ordinal_date_unchecked`),
            // and calling them with nondeterministic arguments manufactures false alarms
            // in every harness that generates the type. Unsafe constructors are excluded
            // for the same reason: their preconditions are the caller's obligation.
            if tcx.is_doc_hidden(item) {
                continue;
            }
            // The constructor may only use the ADT's own generic parameters (inherited via
            // the impl); reject constructors introducing their own generics.
            if tcx
                .generics_of(item)
                .own_params
                .iter()
                .any(|p| !matches!(p.kind, rustc_middle::ty::GenericParamDefKind::Lifetime))
            {
                continue;
            }
            let Some(ctor_def) = to_fn_def(tcx, item) else { continue };
            // Instantiate the impl's generics with the ADT instantiation's arguments. For
            // phase 1, only support non-generic ADTs (no substitution needed).
            if !adt_args.0.is_empty() {
                continue;
            }
            let fn_sig = ctor_def.fn_sig().skip_binder();
            if fn_sig.safety == rustc_public::mir::Safety::Unsafe {
                continue;
            }
            // Zero-argument constructors produce a single value, which destroys the coverage
            // a nondeterministic harness is meant to provide, and is actively harmful for
            // environment-reading constructors (e.g. Instant::now() reaches clock_gettime,
            // which Kani does not support, failing every harness that generates the type).
            if fn_sig.inputs().is_empty() {
                continue;
            }
            let ret = fn_sig.output();
            let shape = if ret == ty {
                CtorReturn::Direct
            } else if let TyKind::RigidTy(RigidTy::Adt(wrap_def, wrap_args)) = ret.kind() {
                let name = wrap_def.name();
                let payload = wrap_args.0.first().and_then(|a| match a {
                    GenericArgKind::Type(t) => Some(*t),
                    _ => None,
                });
                if payload != Some(ty) {
                    continue;
                } else if name == "core::option::Option" || name == "std::option::Option" {
                    CtorReturn::OptionOf
                } else if name == "core::result::Result" || name == "std::result::Result" {
                    CtorReturn::ResultOf
                } else {
                    continue;
                }
            } else {
                continue;
            };
            // Every constructor argument must be plainly generatable (implements or derives
            // Arbitrary); constructor arguments do not get the argument-position extensions
            // (slices, smart pointers, nested constructors) in phase 1.
            if !fn_sig.inputs().iter().all(|input| {
                !has_escaping_bound_vars(tcx, *input)
                    && implements_arbitrary(*input, kani_any_def, ty_arbitrary_cache)
            }) {
                continue;
            }
            let Some(ctor_args) = ctor_args_with_lifetimes(tcx, item, &GenericArgs(vec![])) else {
                continue;
            };
            let Ok(instance) = Instance::resolve(ctor_def, &ctor_args) else {
                continue;
            };
            if !instance.has_body() {
                continue;
            }
            let n_args = fn_sig.inputs().len();
            let better = match &best {
                None => true,
                Some((_, best_shape, best_n)) => {
                    (shape as u8, std::cmp::Reverse(n_args))
                        < (*best_shape as u8, std::cmp::Reverse(*best_n))
                }
            };
            if better {
                best = Some((instance, shape, n_args));
            }
        }
    }
    best.map(|(inst, shape, _)| (inst, shape))
}

/// Convert an internal DefId of a function-like item to a stable FnDef.
fn to_fn_def(tcx: TyCtxt, def_id: rustc_span::def_id::DefId) -> Option<FnDef> {
    let ty = rustc_internal::stable(tcx.type_of(def_id)).value;
    match ty.kind() {
        TyKind::RigidTy(RigidTy::FnDef(def, _)) => Some(def),
        _ => None,
    }
}

/// If `ty` is `Vec<T>` with the default allocator, return `T`.
pub fn vec_elem_ty(ty: Ty) -> Option<Ty> {
    let TyKind::RigidTy(RigidTy::Adt(def, ref args)) = ty.kind() else { return None };
    let name = def.name();
    if name != "std::vec::Vec" && name != "alloc::vec::Vec" {
        return None;
    }
    // Vec<T, A = Global>: only the default allocator is supported (the model allocates via
    // the global allocator). The allocator parameter is defaulted, so a crate naming a
    // custom allocator produces a second type argument != Global.
    let mut ty_args = args.0.iter().filter_map(|a| match a {
        GenericArgKind::Type(t) => Some(*t),
        _ => None,
    });
    let elem = ty_args.next()?;
    // Only the default `Global` allocator is supported. Match the allocator type exactly rather
    // than by substring, so a custom allocator whose name merely contains "Global" (e.g.
    // `MyGlobalAlloc`) is not misclassified as the default.
    if let Some(alloc_ty) = ty_args.next() {
        let is_global = matches!(
            alloc_ty.kind(),
            TyKind::RigidTy(RigidTy::Adt(def, _))
                if matches!(def.name().as_str(), "std::alloc::Global" | "alloc::alloc::Global")
        );
        if !is_global {
            return None;
        }
    }
    Some(elem)
}

/// Whether `&[T]` arguments with this element type qualify for *unbounded* generation
/// (`KaniModel::AnySliceRefUnbounded`): raw nondeterministic memory must be a sound AND
/// complete model of the element's values *without any validity assumption*, i.e. every bit
/// pattern must be a valid element. This holds exactly for the primitive integer and float
/// types.
///
/// Types with validity constraints (bool, char, NonZero, ranged newtypes) are excluded even
/// though the `SliceValidityAssume` hook can express byte-width niche constraints: CBMC's
/// default (SAT) backend only instantiates quantifiers with *constant* bounds, and silently
/// degrades symbolic-bound quantifiers to unconstrained free variables
/// (`boolbvt::finish_eager_conversion_quantifiers` -> `conversion_failed`), which would make
/// the validity assumption vacuous. SMT backends (e.g. `--solver z3`) handle the quantified
/// assumption, including multi-byte elements; routing niched element types here can be
/// revisited when CBMC's SAT backend learns symbolic-bound instantiation or Kani selects
/// backends per harness.
pub fn slice_elem_unbounded_ok(_tcx: TyCtxt, ty: Ty) -> bool {
    matches!(
        ty.kind(),
        TyKind::RigidTy(RigidTy::Int(_))
            | TyKind::RigidTy(RigidTy::Uint(_))
            | TyKind::RigidTy(RigidTy::Float(_))
    )
}

/// The bit width of a scalar-ABI type (integer primitives and enum discriminant types).
pub fn scalar_width_bits(tcx: TyCtxt, ty: Ty) -> Option<u64> {
    use rustc_abi::{BackendRepr, Primitive, Scalar};
    let internal_ty = rustc_internal::internal(tcx, ty);
    let layout = tcx
        .layout_of(rustc_middle::ty::TypingEnv::fully_monomorphized().as_query_input(internal_ty))
        .ok()?;
    let BackendRepr::Scalar(scalar) = layout.backend_repr else { return None };
    let Scalar::Initialized { value, .. } = scalar else { return None };
    let Primitive::Int(int, _) = value else { return None };
    Some(int.size().bits())
}

/// The niche constraint of a scalar-ABI type: the width of the scalar in bits, and the
/// (possibly wrapping) inclusive range of valid bit patterns.
/// Returns None for non-scalar ABIs, float scalars, and scalars whose valid range covers every
/// bit pattern. Pointer scalars are supported (their width is the target's pointer size), which
/// is what lets `!null` pattern types such as `NonNull<T>`'s field report their niche.
///
/// Rationale: a layout niche is a language-level validity invariant (rustc packs enum
/// variants into the invalid patterns), so a synthesized `kani::any` body must not produce
/// values outside it -- they are as invalid as a `bool` holding 3. Assuming the range is
/// therefore sound by construction and requires no reporting caveat.
pub struct ScalarNiche {
    /// Width of the scalar in bits (8, 16, 32, 64 or 128).
    pub bits: u64,
    /// Inclusive start of the valid range (bit pattern).
    pub start: u128,
    /// Inclusive end of the valid range (bit pattern). If `end < start`, the range wraps.
    pub end: u128,
}

pub fn scalar_niche(tcx: TyCtxt, ty: Ty) -> Option<ScalarNiche> {
    use rustc_abi::{BackendRepr, Primitive, Scalar};
    let internal_ty = rustc_internal::internal(tcx, ty);
    let layout = tcx
        .layout_of(rustc_middle::ty::TypingEnv::fully_monomorphized().as_query_input(internal_ty))
        .ok()?;
    let BackendRepr::Scalar(scalar) = layout.backend_repr else { return None };
    let Scalar::Initialized { value, valid_range } = scalar else { return None };
    let bits = match value {
        Primitive::Int(int, _) => int.size().bits(),
        // A `bool` occupies one byte. It was `Int(I8, false)` before rust-lang/rust#165481.
        Primitive::Bool => 8,
        Primitive::Pointer(_) => tcx.data_layout.pointer_size().bits(),
        Primitive::Float(_) => return None,
    };
    let full = if bits == 128 { u128::MAX } else { (1u128 << bits) - 1 };
    if valid_range.start == 0 && valid_range.end == full {
        return None;
    }
    // A `Transmute` to the width-matched uint is only well-formed if the type occupies exactly
    // the scalar's bytes. rustc is not known to report a `Scalar` ABI with padding, but bail out
    // rather than emit an ill-sized cast: losing the constraint can only cause a (visible) false
    // alarm, whereas comparing the wrong bits could assume `false` and silently make the harness
    // vacuous.
    if layout.size.bits() != bits {
        return None;
    }
    Some(ScalarNiche { bits, start: valid_range.start, end: valid_range.end })
}

/// Inspect an `assume_safe::<T>()` (c.f. `KaniModel::AssumeSafe`) instantiation to determine if
/// `T: Invariant`. The model looks like:
/// ```rust
/// fn assume_safe<T: Invariant>(value: T) -> T {
///   kani::assume(value.is_safe());
///   value
/// }
/// ```
/// So we iterate over the call terminators in its body (`<T as Invariant>::is_safe` and
/// `kani::assume`) and try to resolve them to Instances.
/// `T` implements `Invariant` iff every callee resolves successfully (only the `is_safe` call
/// can fail to resolve, and it does iff `T` does not implement `Invariant`).
fn implements_invariant(
    ty: Ty,
    assume_safe_def: FnDef,
    ty_invariant_cache: &mut FxHashMap<Ty, bool>,
) -> bool {
    if let Some(v) = ty_invariant_cache.get(&ty) {
        return *v;
    }

    if ty.kind().rigid().is_none() {
        return false;
    }

    let assume_safe_body =
        Instance::resolve(assume_safe_def, &GenericArgs(vec![GenericArgKind::Type(ty)]))
            .unwrap()
            .body()
            .unwrap();

    let res = assume_safe_body.blocks.iter().all(|bb| {
        let TerminatorKind::Call { func, .. } = &bb.terminator.kind else {
            return true;
        };
        if let TyKind::RigidTy(RigidTy::FnDef(def, args)) =
            func.ty(assume_safe_body.arg_locals()).unwrap().kind()
        {
            Instance::resolve(def, &args).is_ok()
        } else {
            true
        }
    });
    ty_invariant_cache.insert(ty, res);
    res
}

/// Whether `ty` is statically sized. Nondeterministic-value generation (and the resolution
/// checks probing for it) must not instantiate generic models with unsized types: apart from
/// being ungeneratable, this can crash constant evaluation during body retrieval.
fn ty_is_sized(tcx: TyCtxt, ty: Ty) -> bool {
    rustc_internal::internal(tcx, ty)
        .is_sized(*tcx.at(rustc_span::DUMMY_SP), rustc_middle::ty::TypingEnv::fully_monomorphized())
}

/// The smart-pointer types for which automatic harnesses can generate nondeterministic values
/// via dedicated (optional) models, c.f. `KaniModel::is_optional`.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum SmartPointerKind {
    Arc,
    Box,
    Rc,
}

/// If `ty` is `Box<T>`, `Rc<T>`, or `Arc<T>`, return the pointer kind and the pointee type `T`.
/// Note that `Box<T, A>`/`Rc<T, A>`/`Arc<T, A>` with a non-default allocator are not
/// recognized, and unsized pointees (e.g. `Box<[T]>`) are rejected by the caller's
/// Arbitrary check on the pointee.
fn smart_pointer_pointee(tcx: TyCtxt, ty: Ty) -> Option<(SmartPointerKind, Ty)> {
    let TyKind::RigidTy(RigidTy::Adt(def, args)) = ty.kind() else {
        return None;
    };

    let kind = if def.is_box() {
        SmartPointerKind::Box
    } else {
        let def_id = rustc_internal::internal(tcx, def.def_id());
        if tcx.get_diagnostic_item(rustc_span::sym::Rc) == Some(def_id) {
            SmartPointerKind::Rc
        } else if tcx.get_diagnostic_item(rustc_span::sym::Arc) == Some(def_id) {
            SmartPointerKind::Arc
        } else {
            return None;
        }
    };

    // The first generic argument is the pointee. (The remaining argument is the allocator,
    // which is validated by the model return-type check in `smart_pointer_model_instance`.)
    let pointee = args.0.iter().find_map(|arg| match arg {
        GenericArgKind::Type(ty) => Some(*ty),
        _ => None,
    })?;
    if !ty_is_sized(tcx, pointee) {
        return None;
    }
    Some((kind, pointee))
}

/// Whether a nondeterministic value of `ty` can contain an `Rc` or `Arc`.
///
/// Kani models the reference-count state of generated `Rc`/`Arc` values with only finitely many
/// representatives (<https://github.com/model-checking/kani/issues/4752>), so automatic harnesses
/// generating such values are marked "(refcount)" in reports, c.f. `AutoHarnessCaveats`.
///
/// The walk follows references, raw pointers, arrays, slices, tuples, pattern types, ADT fields
/// (with the ADT's generic arguments substituted) and ADT generic arguments, so `Rc`/`Arc`
/// nested in other types (`Box<Rc<T>>`, `Vec<Arc<T>>`, structs with `Rc` fields, ...) is found
/// regardless of how the enclosing value is generated: a hand-written `Arbitrary`
/// implementation that builds an `Rc` itself also produces a finitely modeled count.
/// `PhantomData<T>` holds no value of `T` and is skipped.
///
/// This over-approximates (a type parameter only used, e.g., as a marker in a non-`PhantomData`
/// field of a foreign type would still be reported), which only risks a spurious caveat. To keep
/// that the only failure mode, the walk reports `true` if it exceeds its budget (e.g. for
/// polymorphically recursive types). Values not visible in the type (behind `dyn Trait`, or
/// function pointers) cannot be generated by automatic harnesses and are not considered.
pub(crate) fn contains_refcounted_ptr(tcx: TyCtxt, ty: Ty, visited: &mut FxHashSet<Ty>) -> bool {
    const BUDGET: usize = 256;
    if !visited.insert(ty) {
        return false;
    }
    if visited.len() > BUDGET {
        return true;
    }
    match ty.kind() {
        TyKind::RigidTy(
            RigidTy::Ref(_, inner, _)
            | RigidTy::RawPtr(inner, _)
            | RigidTy::Array(inner, _)
            | RigidTy::Slice(inner)
            | RigidTy::Pat(inner, _),
        ) => contains_refcounted_ptr(tcx, inner, visited),
        TyKind::RigidTy(RigidTy::Tuple(elems)) => {
            elems.iter().any(|elem| contains_refcounted_ptr(tcx, *elem, visited))
        }
        TyKind::RigidTy(RigidTy::Adt(def, args)) => {
            let def_id = rustc_internal::internal(tcx, def.def_id());
            if tcx.get_diagnostic_item(rustc_span::sym::Rc) == Some(def_id)
                || tcx.get_diagnostic_item(rustc_span::sym::Arc) == Some(def_id)
            {
                return true;
            }
            if tcx.adt_def(def_id).is_phantom_data() {
                return false;
            }
            def.variants_iter().any(|variant| {
                variant
                    .fields()
                    .iter()
                    .any(|field| contains_refcounted_ptr(tcx, field.ty_with_args(&args), visited))
            }) || args.0.iter().any(|arg| match arg {
                GenericArgKind::Type(t) => contains_refcounted_ptr(tcx, *t, visited),
                _ => false,
            })
        }
        _ => false,
    }
}

/// If `ty` is a supported smart-pointer type whose generation model is available, resolve the
/// model for the pointee and return it together with the pointee type. Returns `None` if the
/// model's return type does not match `ty` exactly (e.g. for a non-default allocator).
fn smart_pointer_model_instance(
    tcx: TyCtxt,
    ty: Ty,
    smart_pointer_models: &SmartPointerModels,
) -> Option<(Instance, Ty)> {
    let (kind, pointee) = smart_pointer_pointee(tcx, ty)?;
    let model = smart_pointer_models.for_kind(kind)?;
    let instance =
        Instance::resolve(model, &GenericArgs(vec![GenericArgKind::Type(pointee)])).ok()?;
    let TyKind::RigidTy(RigidTy::FnDef(..)) = instance.ty().kind() else {
        return None;
    };
    let ret_ty = instance.ty().kind().fn_sig()?.skip_binder().output();
    (ret_ty == ty).then_some((instance, pointee))
}

/// The (optional) smart-pointer generation models, c.f. `smart_pointer_pointee`.
/// `None` entries mean the model is unavailable (e.g. in the `no_core` flow, which has no
/// `alloc`), in which case the corresponding smart-pointer types are not supported.
#[derive(Copy, Clone, Debug)]
pub struct SmartPointerModels {
    pub any_arc: Option<FnDef>,
    pub any_box: Option<FnDef>,
    pub any_rc: Option<FnDef>,
}

impl SmartPointerModels {
    pub fn from_kani_functions(
        kani_fns: &std::collections::HashMap<
            crate::kani_middle::kani_functions::KaniFunction,
            FnDef,
        >,
    ) -> Self {
        use crate::kani_middle::kani_functions::KaniModel;
        SmartPointerModels {
            any_arc: kani_fns.get(&KaniModel::AnyArc.into()).copied(),
            any_box: kani_fns.get(&KaniModel::AnyBox.into()).copied(),
            any_rc: kani_fns.get(&KaniModel::AnyRc.into()).copied(),
        }
    }

    pub fn for_kind(&self, kind: SmartPointerKind) -> Option<FnDef> {
        match kind {
            SmartPointerKind::Arc => self.any_arc,
            SmartPointerKind::Box => self.any_box,
            SmartPointerKind::Rc => self.any_rc,
        }
    }
}

/// Inspect a `kani::bounded_any::<T, N>()` (c.f. `KaniModel::BoundedAny`) instantiation to
/// determine if `T: BoundedArbitrary`. The model looks like:
/// ```rust
/// fn bounded_any<T: BoundedArbitrary, const N: usize>() -> T {
///   T::bounded_any::<N>()
/// }
/// ```
/// So we select the terminator that calls `T::bounded_any::<N>()`, then try to resolve it to an
/// Instance; `T` implements `BoundedArbitrary` iff we successfully resolve the Instance
/// (mirroring `implements_arbitrary`).
fn implements_bounded_arbitrary(tcx: TyCtxt, ty: Ty, kani_bounded_any_def: FnDef) -> bool {
    if ty.kind().rigid().is_none() || !ty_is_sized(tcx, ty) {
        return false;
    }

    let args = GenericArgs(vec![
        GenericArgKind::Type(ty),
        GenericArgKind::Const(TyConst::try_from_target_usize(1).unwrap()),
    ]);
    let Ok(instance) = Instance::resolve(kani_bounded_any_def, &args) else {
        return false;
    };
    let Some(body) = instance.body() else {
        return false;
    };

    for bb in body.blocks.iter() {
        let TerminatorKind::Call { func, .. } = &bb.terminator.kind else {
            continue;
        };
        if let TyKind::RigidTy(RigidTy::FnDef(def, args)) =
            func.ty(body.arg_locals()).unwrap().kind()
        {
            return Instance::resolve(def, &args).is_ok();
        }
    }
    false
}

/// Whether `def` is `core::ffi::CStr`.
///
/// Both the eligibility check (`autoharness_supported_arg_ty`) and the harness generation
/// (`call_kani_any_for_ty`) use this, so that they cannot disagree on a `&CStr` argument.
pub fn is_c_str(tcx: TyCtxt, def: AdtDef) -> bool {
    Some(rustc_internal::internal(tcx, def.def_id()))
        == tcx.get_diagnostic_item(rustc_span::sym::cstr_type)
}

/// Whether `def` is `core::byte_str::ByteStr` (`core::bstr` before rust-lang/rust#160912), which
/// has no diagnostic item.
///
/// Shared by the eligibility check and the harness generation, as `is_c_str` is.
///
/// Matching by name means a rename in `core` would silently return these functions to the
/// skipped list; `cargo_autoharness_byte_str` pins a `&ByteStr` function as selected, so the test
/// fails instead.
pub fn is_byte_str(tcx: TyCtxt, def: AdtDef) -> bool {
    let def_id = rustc_internal::internal(tcx, def.def_id());
    tcx.crate_name(def_id.krate) == rustc_span::sym::core
        && tcx
            .opt_parent(def_id)
            .and_then(|module| tcx.opt_item_name(module))
            .is_some_and(|name| name.as_str() == "byte_str")
        && tcx.item_name(def_id).as_str() == "ByteStr"
}

/// Whether `def` is `core::wtf8::Wtf8`, which has no diagnostic item.
///
/// Shared by the eligibility check and the harness generation, as `is_c_str` is.
pub fn is_wtf8(tcx: TyCtxt, def: AdtDef) -> bool {
    let def_id = rustc_internal::internal(tcx, def.def_id());
    tcx.crate_name(def_id.krate) == rustc_span::sym::core
        && tcx
            .opt_parent(def_id)
            .and_then(|module| tcx.opt_item_name(module))
            .is_some_and(|name| name.as_str() == "wtf8")
        && tcx.item_name(def_id).as_str() == "Wtf8"
}

/// The formatting traits whose implementations automatic harnesses can verify via dedicated
/// models, one per trait (c.f. `KaniModel::CheckDebugFmt` and [`FmtTrait::model`]).
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, EnumIter)]
pub enum FmtTrait {
    Binary,
    Debug,
    Display,
    LowerExp,
    LowerHex,
    Octal,
    Pointer,
    UpperExp,
    UpperHex,
}

impl FmtTrait {
    /// The model that formats a nondeterministic value through this trait.
    pub fn model(self) -> KaniModel {
        match self {
            FmtTrait::Binary => KaniModel::CheckBinaryFmt,
            FmtTrait::Debug => KaniModel::CheckDebugFmt,
            FmtTrait::Display => KaniModel::CheckDisplayFmt,
            FmtTrait::LowerExp => KaniModel::CheckLowerExpFmt,
            FmtTrait::LowerHex => KaniModel::CheckLowerHexFmt,
            FmtTrait::Octal => KaniModel::CheckOctalFmt,
            FmtTrait::Pointer => KaniModel::CheckPointerFmt,
            FmtTrait::UpperExp => KaniModel::CheckUpperExpFmt,
            FmtTrait::UpperHex => KaniModel::CheckUpperHexFmt,
        }
    }

    /// The formatting trait `trait_def_id` is, if any.
    ///
    /// Only `Debug`, `Display` and `Pointer` carry a diagnostic item; the other traits are
    /// matched by name inside `core::fmt`.
    fn of_trait(tcx: TyCtxt, trait_def_id: InternalDefId) -> Option<FmtTrait> {
        let diagnostic = |sym| Some(trait_def_id) == tcx.get_diagnostic_item(sym);
        if diagnostic(rustc_span::sym::Debug) {
            return Some(FmtTrait::Debug);
        }
        if diagnostic(rustc_span::sym::Display) {
            return Some(FmtTrait::Display);
        }
        if diagnostic(rustc_span::sym::Pointer) {
            return Some(FmtTrait::Pointer);
        }
        let in_core_fmt = tcx.crate_name(trait_def_id.krate) == rustc_span::sym::core
            && tcx.opt_parent(trait_def_id).and_then(|module| tcx.opt_item_name(module))
                == Some(rustc_span::sym::fmt);
        if !in_core_fmt {
            return None;
        }
        Some(match tcx.item_name(trait_def_id).as_str() {
            "Binary" => FmtTrait::Binary,
            "Octal" => FmtTrait::Octal,
            "LowerHex" => FmtTrait::LowerHex,
            "UpperHex" => FmtTrait::UpperHex,
            "LowerExp" => FmtTrait::LowerExp,
            "UpperExp" => FmtTrait::UpperExp,
            _ => return None,
        })
    }
}

/// If `instance` is the `fmt` method of a formatting trait implementation, return the
/// trait and the implementing (self) type. Such methods take a `&mut Formatter` argument that
/// cannot be generated nondeterministically; instead, the generated harness formats a
/// nondeterministic value of the self type into a discarding sink, which exercises `fmt`
/// through the core formatting machinery with a real `Formatter`.
///
/// Both the eligibility check (`automatic_harness_partition`) and the harness generation
/// (`AutomaticHarnessPass`) go through this function, so that they cannot disagree on whether a
/// given function is handled by the formatting models.
fn fmt_impl_self_ty(tcx: TyCtxt, instance: Instance) -> Option<(FmtTrait, Ty)> {
    let def_id = rustc_internal::internal(tcx, instance.def.def_id());

    // A `fmt` method carrying a function contract is out of scope: the automatic *contract*
    // harness calls the function directly (and would therefore need a `Formatter`), and the
    // formatting models reach `fmt` through a function pointer, where contract dispatch does
    // not apply. Bail out so that such a function is reported as skipped for its
    // `&mut Formatter` argument, just like any other function we cannot call.
    if KaniAttributes::for_item(tcx, def_id).has_contract() {
        return None;
    }

    let impl_def_id = tcx.trait_impl_of_assoc(def_id)?;
    let trait_def_id = tcx.impl_trait_ref(impl_def_id).skip_binder().def_id;
    let fmt_trait = FmtTrait::of_trait(tcx, trait_def_id)?;

    // The `fmt` method's first input is `&Self`; peel the reference to obtain the
    // (monomorphic) self type.
    let sig = instance.ty().kind().fn_sig()?.skip_binder();
    let TyKind::RigidTy(RigidTy::Ref(_, self_ty, _)) = sig.inputs().first()?.kind() else {
        return None;
    };

    // The `core::str::pattern` searcher types (`multi_char_eq_searcher_kind`) are supported in
    // argument position only: their values are bounded and need storage that the harness owns,
    // and they neither implement nor can derive `Arbitrary`, which the formatting models
    // require of the self type. Bail out so that their `fmt` methods are handled as ordinary
    // functions, with both arguments generated through the bounded argument path.
    if let TyKind::RigidTy(RigidTy::Adt(def, _)) = self_ty.kind()
        && multi_char_eq_searcher_kind(tcx, def).is_some()
    {
        return None;
    }

    Some((fmt_trait, self_ty))
}

/// Whether a pattern type's base can be generated by `call_kani_any_for_ty`: the base
/// (an integer, bool, etc.) must implement or derive Arbitrary.
///
/// Raw-pointer bases (`*const T is !null`, as in `NonNull<T>`'s field) are not supported: the
/// pointee storage the raw-pointer codegen allocates is a local of whatever body generates the
/// value, and for a struct field that is a synthesized `any()` body -- the pointer would dangle
/// once it returns (the same reason reference fields are rejected in `can_derive_arbitrary`).
fn pat_base_is_derivable(
    base_ty: Ty,
    kani_any_def: FnDef,
    ty_arbitrary_cache: &mut FxHashMap<Ty, bool>,
) -> bool {
    if matches!(base_ty.kind(), TyKind::RigidTy(RigidTy::RawPtr(..))) {
        return false;
    }
    implements_arbitrary(base_ty, kani_any_def, ty_arbitrary_cache)
        || can_derive_arbitrary(base_ty, kani_any_def, ty_arbitrary_cache)
}

/// Whether `ty` is `NonNull<T>`, matched by crate and name: the path match in `nonnull_pointee`
/// misses it while `core` itself is compiled, which is the `verify-std` case that matters here.
fn is_nonnull(ty: Ty) -> bool {
    let TyKind::RigidTy(RigidTy::Adt(def, _)) = ty.kind() else { return false };
    def.krate().name == "core" && def.trimmed_name() == "NonNull"
}

/// Whether `ty` is `NonNull<T>` or holds one through a type argument, tuple element or array
/// element. A field of such a type (e.g. `Option<NonNull<T>>`) is built by its own `Arbitrary`
/// impl, which builds the `NonNull` through the same `NonNull` impl.
fn contains_nonnull(ty: Ty) -> bool {
    if is_nonnull(ty) {
        return true;
    }
    match ty.kind() {
        TyKind::RigidTy(RigidTy::Adt(_, args)) => {
            args.0.iter().any(|arg| matches!(arg, GenericArgKind::Type(t) if contains_nonnull(*t)))
        }
        TyKind::RigidTy(RigidTy::Tuple(tys)) => tys.iter().any(|t| contains_nonnull(*t)),
        TyKind::RigidTy(RigidTy::Array(t, _) | RigidTy::Slice(t)) => contains_nonnull(t),
        _ => false,
    }
}

/// Is `ty` a struct or enum whose fields/variants implement Arbitrary, or a reference to such a
/// type?
fn can_derive_arbitrary(
    ty: Ty,
    kani_any_def: FnDef,
    ty_arbitrary_cache: &mut FxHashMap<Ty, bool>,
) -> bool {
    let mut variants_can_derive = |def: AdtDef, args: GenericArgs| {
        for variant in def.variants_iter() {
            let fields = variant.fields();
            let mut fields_impl_arbitrary = true;
            for ty in fields.iter().map(|field| field.ty_with_args(&args)) {
                if contains_nonnull(ty) {
                    // A `NonNull` field, or one holding a `NonNull` (see `contains_nonnull`), is
                    // not synthesized, even where `NonNull` implements `Arbitrary`
                    // (verify-rust-std's impl casts an arbitrary integer): the derived value would
                    // point to no allocation, as with the raw-pointer pattern bases refused in
                    // `pat_base_is_derivable`.
                    fields_impl_arbitrary = false;
                } else if let TyKind::RigidTy(RigidTy::Adt(..)) = ty.kind() {
                    // Prefer the field type's own `Arbitrary` implementation: a hand-written
                    // impl can exist even for a type that itself contains references (and so is
                    // not compiler-derivable), and the synthesized `any()` would call it via
                    // `kani::any::<Field>()`. Only fall back to synthesizing one if it has none.
                    fields_impl_arbitrary &=
                        implements_arbitrary(ty, kani_any_def, ty_arbitrary_cache)
                            || can_derive_arbitrary(ty, kani_any_def, ty_arbitrary_cache);
                } else if let TyKind::RigidTy(RigidTy::Ref(..)) = ty.kind() {
                    // A bare reference *field* cannot be synthesized: the storage for the referent
                    // would live inside the synthesized `any()` body and dangle once it returns,
                    // and (unlike an ADT field) a reference type cannot carry a hand-written
                    // `Arbitrary` impl (orphan rule). (Only `&'static` fields reach this point:
                    // reference fields with a lifetime parameter make the ADT's generic arguments
                    // contain a lifetime, which is rejected below.)
                    // Note that this differs from *top-level argument* references, for which
                    // the harness itself owns the storage.
                    fields_impl_arbitrary = false;
                } else if let TyKind::RigidTy(RigidTy::Pat(base_ty, _)) = ty.kind() {
                    fields_impl_arbitrary &=
                        pat_base_is_derivable(base_ty, kani_any_def, ty_arbitrary_cache);
                } else {
                    fields_impl_arbitrary &=
                        implements_arbitrary(ty, kani_any_def, ty_arbitrary_cache);
                }
            }
            if !fields_impl_arbitrary {
                return false;
            }
        }
        true
    };

    if let TyKind::RigidTy(RigidTy::Adt(def, args)) = ty.kind() {
        for arg in &args.0 {
            if let GenericArgKind::Lifetime(..) = arg {
                return false;
            }
        }

        match def.kind() {
            AdtKind::Enum => {
                // Enums with no variants cannot be instantiated
                if def.num_variants() == 0 {
                    return false;
                }
                variants_can_derive(def, args)
            }
            AdtKind::Struct => variants_can_derive(def, args),
            AdtKind::Union => false,
        }
    } else if let TyKind::RigidTy(RigidTy::Ref(_, inner_ty, _)) = ty.kind() {
        can_derive_arbitrary(inner_ty, kani_any_def, ty_arbitrary_cache)
    } else if let TyKind::RigidTy(RigidTy::Pat(base_ty, _)) = ty.kind() {
        pat_base_is_derivable(base_ty, kani_any_def, ty_arbitrary_cache)
    } else {
        false
    }
}

/// A `core::str::pattern` searcher type backed by a `MultiCharEqSearcher` (the associated
/// searcher for the char patterns `[char; N]`, `&[char; N]` and `&[char]`), for which a
/// dedicated generation model exists (`KaniModel::AnyCharArraySearcher`/`AnyCharArrayRefSearcher`/
/// `AnyCharSliceSearcher`).
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum MultiCharEqSearcherKind {
    Array,
    ArrayRef,
    Slice,
}

/// Whether `def` is one of
/// `core::str::pattern::{CharArraySearcher, CharArrayRefSearcher, CharSliceSearcher}`.
///
/// Both the eligibility check (`autoharness_supported_arg_ty`) and the harness generation
/// (`call_kani_any_for_ty`) use this, so that they cannot disagree.
///
/// This matches the definition's own path (crate name plus `DefPathData` segments) rather than
/// `tcx.def_path_str`: `def_path_str` renders through whichever module re-exports the item
/// (`std::str::pattern` vs `core::str::pattern`), and `strip_local_crate_prefix` in this file
/// only special-cases that rendering for the *local* crate, so a printed-string comparison would
/// disagree between the normal flow (`core` external) and the verify-std flow (`core` local).
pub fn multi_char_eq_searcher_kind(tcx: TyCtxt, def: AdtDef) -> Option<MultiCharEqSearcherKind> {
    use rustc_hir::definitions::DefPathData;

    let def_id = rustc_internal::internal(tcx, def.def_id());
    let path = tcx.def_path(def_id);
    if tcx.crate_name(path.krate).as_str() != "core" {
        return None;
    }

    // `core::str::pattern::<Name>`: two module segments, then the item's own name.
    let [module1, module2, item] = path.data.as_slice() else { return None };
    let DefPathData::TypeNs(module1) = &module1.data else { return None };
    let DefPathData::TypeNs(module2) = &module2.data else { return None };
    let DefPathData::TypeNs(item) = &item.data else { return None };
    if module1.as_str() != "str" || module2.as_str() != "pattern" {
        return None;
    }

    // Match the exact final segment: `CharArraySearcher` and `CharArrayRefSearcher` share a
    // prefix, so a substring/`starts_with` check would conflate them.
    match item.as_str() {
        "CharArraySearcher" => Some(MultiCharEqSearcherKind::Array),
        "CharArrayRefSearcher" => Some(MultiCharEqSearcherKind::ArrayRef),
        "CharSliceSearcher" => Some(MultiCharEqSearcherKind::Slice),
        _ => None,
    }
}

/// How an automatic harness can generate a nondeterministic value of a given argument type,
/// c.f. `autoharness_supported_arg_ty`.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum ArgSupport {
    /// An unbounded nondeterministic value, via (implemented or compiler-derived) `Arbitrary`.
    Arbitrary,
    /// A *bounded* nondeterministic value; verification results only hold up to the bound.
    /// Only used if the user passed `--bounded-arguments`.
    Bounded,
    /// The type is not supported.
    Unsupported,
}

/// Determine how an automatic harness can generate a nondeterministic value of type `ty` for a
/// harness argument.
/// In addition to the types that implement or can derive `Arbitrary`, automatic harnesses support:
/// - raw pointer arguments, as long as the pointee type (after peeling all raw pointer layers)
///   implements or can derive `Arbitrary`: for those, the harness generates a pointer in a
///   nondeterministic allocation state (null, out of bounds, or valid), c.f. `KaniModel::AnyPtr`;
/// - slice references (`&[T]`/`&mut [T]`, provided `T` implements or can derive `Arbitrary`) and
///   string slices (`&str`): for those, the harness generates a slice of *bounded* nondeterministic
///   length backed by harness-local storage, c.f. `KaniModel::AnySliceRef` and
///   `KaniModel::AnyStrRef` (reported as [ArgSupport::Bounded]);
/// - types that implement `BoundedArbitrary` (e.g. `Vec<T>`, `String`, or user types deriving
///   it): the harness generates a bounded nondeterministic value via `KaniModel::BoundedAny`
///   (reported as [ArgSupport::Bounded]).
/// - `Box<T>`/`Rc<T>`/`Arc<T>` arguments whose pointee `T` implements or can derive `Arbitrary`,
///   provided the corresponding (optional) generation model is available, c.f.
///   `smart_pointer_model_instance`: a smart pointer to `T` covers exactly the values of `T`, so
///   these are *unbounded* (reported as [ArgSupport::Arbitrary]).
///
/// Note that raw pointers and slice/string references are only supported as immediate harness
/// arguments (raw pointers also through other raw pointers): such a type behind a reference or
/// inside an ADT remains unsupported, since the pointee/backing storage that the generated harness
/// allocates would not outlive the generated value.
fn autoharness_supported_arg_ty(
    tcx: TyCtxt,
    ty: Ty,
    kani_any_def: FnDef,
    kani_bounded_any_def: FnDef,
    smart_pointer_models: &SmartPointerModels,
    ty_arbitrary_cache: &mut FxHashMap<Ty, bool>,
) -> ArgSupport {
    let arbitrary_or_derive = |ty: Ty, cache: &mut FxHashMap<Ty, bool>| {
        if implements_arbitrary(ty, kani_any_def, cache)
            || can_derive_arbitrary(ty, kani_any_def, cache)
        {
            ArgSupport::Arbitrary
        } else {
            ArgSupport::Unsupported
        }
    };

    if let TyKind::RigidTy(RigidTy::RawPtr(inner_ty, _)) = ty.kind() {
        // A raw pointer is supported as long as its pointee is: propagate the pointee's verdict,
        // so a pointer to a bounded pointee (e.g. `*mut &[T]`) is itself reported as bounded.
        autoharness_supported_arg_ty(
            tcx,
            inner_ty,
            kani_any_def,
            kani_bounded_any_def,
            smart_pointer_models,
            ty_arbitrary_cache,
        )
    } else if let TyKind::RigidTy(RigidTy::Ref(_, inner_ty, inner_mutability)) = ty.kind() {
        match inner_ty.kind() {
            TyKind::RigidTy(RigidTy::Slice(elem_ty)) => {
                if arbitrary_or_derive(elem_ty, ty_arbitrary_cache) == ArgSupport::Arbitrary {
                    ArgSupport::Bounded
                } else {
                    ArgSupport::Unsupported
                }
            }
            // There is no way to obtain a `&mut str` from our nondeterministic byte storage
            // without breaking the UTF-8 safety invariant on writes, so only support `&str`.
            TyKind::RigidTy(RigidTy::Str) => {
                if inner_mutability == Mutability::Not {
                    ArgSupport::Bounded
                } else {
                    ArgSupport::Unsupported
                }
            }
            // A `&CStr` is the bytes of nondeterministic storage up to its first NUL, a
            // `&ByteStr` a prefix of it and a `&Wtf8` its longest valid WTF-8 prefix, c.f.
            // `any_c_str_ref`, `any_byte_str_ref` and `any_wtf8_ref`. Immutable only, as for
            // `&str`.
            TyKind::RigidTy(RigidTy::Adt(def, _))
                if is_c_str(tcx, def) || is_byte_str(tcx, def) || is_wtf8(tcx, def) =>
            {
                if inner_mutability == Mutability::Not {
                    ArgSupport::Bounded
                } else {
                    ArgSupport::Unsupported
                }
            }
            // A `Formatter` is built by `any_formatter` over a harness-local sink, with its width
            // and precision bounded; `fmt` methods take it mutably, so both mutabilities.
            TyKind::RigidTy(RigidTy::Adt(def, _)) if is_formatter(tcx, def) => ArgSupport::Bounded,
            // A reference to a `core::str::pattern` searcher (`multi_char_eq_searcher_kind`) is
            // supported for both `&T` and `&mut T`: the searcher's own by-value generation model
            // already exists for all three kinds, and a reference to a type this function already
            // knows how to generate is always fine.
            TyKind::RigidTy(RigidTy::Adt(def, _))
                if multi_char_eq_searcher_kind(tcx, def).is_some() =>
            {
                ArgSupport::Bounded
            }
            _ => arbitrary_or_derive(ty, ty_arbitrary_cache),
        }
    } else {
        if let TyKind::RigidTy(RigidTy::Adt(def, _)) = ty.kind()
            && multi_char_eq_searcher_kind(tcx, def).is_some()
        {
            // Checked before `arbitrary_or_derive`: that call reaches `can_derive_arbitrary`,
            // which rejects any `Adt` whose generic args contain a lifetime, and all three of
            // these searcher types have one. Their own by-value generation model already
            // exists (`multi_char_eq_searcher_kind`'s doc comment lists it per kind).
            ArgSupport::Bounded
        } else if arbitrary_or_derive(ty, ty_arbitrary_cache) == ArgSupport::Arbitrary {
            ArgSupport::Arbitrary
        } else if smart_pointer_model_instance(tcx, ty, smart_pointer_models).is_some_and(
            |(_, pointee)| {
                arbitrary_or_derive(pointee, ty_arbitrary_cache) == ArgSupport::Arbitrary
            },
        ) {
            // A smart pointer to `T` covers exactly the values of `T`, so it is unbounded.
            ArgSupport::Arbitrary
        } else if implements_bounded_arbitrary(tcx, ty, kani_bounded_any_def) {
            ArgSupport::Bounded
        } else {
            ArgSupport::Unsupported
        }
    }
}
