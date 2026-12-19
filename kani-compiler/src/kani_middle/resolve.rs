// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
//
//! This module contains code for resolving strings representing paths (simple and qualified) to
//! `DefId`s for functions and methods. For the definition of a path, see
//! <https://doc.rust-lang.org/reference/paths.html>.
//!
//! Note that glob use statements can form loops. The paths can also walk through the loop.

use crate::kani_middle::{ctor_args_with_lifetimes, stable_fn_def};
use quote::ToTokens;
use rustc_hir::def::{DefKind, Res};
use rustc_hir::def_id::{CRATE_DEF_INDEX, DefId, LOCAL_CRATE, LocalDefId, LocalModId};
use rustc_hir::{ItemKind, UseKind, UseTree};
use rustc_middle::ty::fast_reject::{self, TreatParams};
use rustc_middle::ty::{GenericParamDefKind, TyCtxt};
use rustc_public::CrateDef;
use rustc_public::mir::mono::Instance;
use rustc_public::rustc_internal;
use rustc_public::ty::{
    AssocItem, FnDef, GenericArgKind, GenericArgs, RigidTy, TraitDef, Ty, TyKind,
};
use std::collections::HashSet;
use std::fmt;
use std::iter::Peekable;
use syn::{PathArguments, PathSegment, QSelf, TypePath};
use tracing::{debug, debug_span};

mod type_resolution;

macro_rules! validate_kind {
    ($tcx:ident, $id:ident, $expected:literal, $kind:pat) => {{
        let def_kind = $tcx.def_kind($id);
        if matches!(def_kind, $kind) {
            Ok($id)
        } else {
            Err(ResolveError::UnexpectedType { $tcx, item: $id, expected: $expected })
        }
    }};
}
pub(crate) use validate_kind;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FnResolution {
    Fn(FnDef),
    FnImpl { def: FnDef, ty: Ty },
}

impl FnResolution {
    pub fn def(&self) -> FnDef {
        match self {
            Self::Fn(def) => *def,
            Self::FnImpl { def, .. } => *def,
        }
    }
}

/// Resolve a path to a function / method.
///
/// The path can either be a simple path or a qualified path.
pub fn resolve_fn_path<'tcx>(
    tcx: TyCtxt<'tcx>,
    current_module: LocalDefId,
    path: &TypePath,
) -> Result<FnResolution, ResolveError<'tcx>> {
    let _span = debug_span!("resolve_fn_path", ?path).entered();
    match &path.qself {
        // Qualified path for a trait method implementation, like `<Foo as Bar>::bar`.
        Some(QSelf { ty: syn_ty, position, .. }) if *position > 0 => {
            // Resolve the self type and DefId of the trait definition method.
            // E.g., in path <usize as SliceIndex<[i32]>>::get_unchecked, ty = `usize` and `trait_fn_id` is the ID of `get_unchecked`
            // in the definition of the `SliceIndex`` trait.
            let ty = type_resolution::resolve_ty(tcx, current_module, syn_ty)?;
            if matches!(ty.kind(), TyKind::RigidTy(RigidTy::Dynamic(..))) {
                return Err(ResolveError::UnsupportedPath { kind: "trait object self type" });
            }
            let trait_fn_id = resolve_path(tcx, current_module, &path.path)?;
            validate_kind!(tcx, trait_fn_id, "function / method", DefKind::Fn | DefKind::AssocFn)?;
            // Extract generic args from the trait segment (e.g., <u32> from Convert<u32>).
            // For `<Type as crate::mod::Trait<u32>>::method`, segments after `as` are
            // [crate, mod, Trait<u32>, method]. The trait segment with generic args is
            // always second-to-last (last is the method name).
            let trait_generic_args = path
                .path
                .segments
                .iter()
                .rev()
                .nth(1) // The trait segment is second-to-last (last is the method name)
                .and_then(|seg| {
                    if let syn::PathArguments::AngleBracketed(args) = &seg.arguments {
                        Some(args)
                    } else {
                        None
                    }
                });
            resolve_in_trait_impl(tcx, Some(current_module), ty, trait_fn_id, trait_generic_args)
        }
        // Qualified path for a primitive type, such as `<[u8]::sort>`.
        Some(QSelf { ty: syn_ty, .. }) if type_resolution::is_type_primitive(syn_ty) => {
            let ty = type_resolution::resolve_ty(tcx, current_module, syn_ty)?;
            let resolved = resolve_in_primitive(tcx, ty, path.path.segments.iter())?;
            if resolved.segments.is_empty() {
                Ok(FnResolution::Fn(stable_fn_def(tcx, resolved.base).unwrap()))
            } else {
                Err(ResolveError::UnexpectedType { tcx, item: resolved.base, expected: "module" })
            }
        }
        // Qualified path for a non-primitive type, such as `<Bar>::foo>`.
        Some(QSelf { ty: syn_ty, .. }) => {
            let ty = type_resolution::resolve_ty(tcx, current_module, syn_ty)?;
            let def_id = resolve_in_user_type(tcx, ty, path.path.segments.iter())?;
            validate_kind!(tcx, def_id, "function / method", DefKind::Fn | DefKind::AssocFn)?;
            Ok(FnResolution::Fn(stable_fn_def(tcx, def_id).unwrap()))
        }
        // Simple path
        None => {
            let def_id = resolve_path(tcx, current_module, &path.path)?;
            validate_kind!(tcx, def_id, "function / method", DefKind::Fn | DefKind::AssocFn)?;
            Ok(FnResolution::Fn(stable_fn_def(tcx, def_id).unwrap()))
        }
    }
}

/// Attempts to resolve a path (in the form of a string) to a function / method `DefId`.
pub fn resolve_fn<'tcx>(
    tcx: TyCtxt<'tcx>,
    current_module: LocalDefId,
    path_str: &str,
) -> Result<DefId, ResolveError<'tcx>> {
    let _span = debug_span!("resolve_fn", ?path_str, ?current_module).entered();
    let path = syn::parse_str(path_str).map_err(|err| ResolveError::InvalidPath {
        msg: format!("Expected a path, but found `{path_str}`. {err}"),
    })?;
    let result = resolve_fn_path(tcx, current_module, &path)?;
    Ok(rustc_internal::internal(tcx, result.def().def_id()))
}

/// Resolve a path string to a `DefId` for any item (not just functions).
pub fn resolve_item<'tcx>(
    tcx: TyCtxt<'tcx>,
    current_module: LocalDefId,
    path_str: &str,
) -> Result<DefId, ResolveError<'tcx>> {
    let _span = debug_span!("resolve_item", ?path_str, ?current_module).entered();
    let path: syn::Path = syn::parse_str(path_str).map_err(|err| ResolveError::InvalidPath {
        msg: format!("Expected a path, but found `{path_str}`. {err}"),
    })?;
    resolve_path(tcx, current_module, &path)
}

/// Attempts to resolve a simple path (in the form of a string) to a `DefId`.
/// The current module is provided as an argument in order to resolve relative
/// paths.
fn resolve_path<'tcx>(
    tcx: TyCtxt<'tcx>,
    current_module: LocalDefId,
    path: &syn::Path,
) -> Result<DefId, ResolveError<'tcx>> {
    debug!(?path, "resolve_path");
    let path = resolve_prefix(tcx, current_module, path)?;
    path.segments
        .into_iter()
        .try_fold((path.base, path.base_path_args.clone()), |(base, base_path_args), segment| {
            let name = segment.ident.to_string();
            let def_kind = tcx.def_kind(base);
            let base = match def_kind {
                DefKind::ForeignMod | DefKind::Mod => resolve_in_module(tcx, base, &name),
                DefKind::Struct | DefKind::Enum | DefKind::Union => {
                    resolve_in_type_def(tcx, base, &base_path_args, &name)
                }
                DefKind::Trait => resolve_in_trait_def(tcx, base, &name),
                kind => {
                    debug!(?base, ?kind, "resolve_path: unexpected item");
                    Err(ResolveError::UnexpectedType { tcx, item: base, expected: "module" })
                }
            };
            base.map(|base| (base, segment.arguments))
        })
        .map(|it| it.0)
}

/// Provide information about where the resolution failed.
/// Todo: Add error message.
pub enum ResolveError<'tcx> {
    /// Ambiguous glob resolution.
    AmbiguousGlob { tcx: TyCtxt<'tcx>, name: String, base: DefId, candidates: Vec<DefId> },
    /// Ambiguous partial path (multiple inherent impls, c.f. https://github.com/model-checking/kani/issues/3773)
    AmbiguousPartialPath { tcx: TyCtxt<'tcx>, name: String, base: DefId, candidates: Vec<DefId> },
    /// Use super past the root of a crate.
    ExtraSuper,
    /// Generic arguments do not match the declaration.
    InvalidGenericArguments { reason: String },
    /// Invalid path.
    InvalidPath { msg: String },
    /// Unable to find an item.
    MissingItem { tcx: TyCtxt<'tcx>, base: DefId, unresolved: String },
    /// Unable to find the specified implementation of a trait.
    MissingTraitImpl { tcx: TyCtxt<'tcx>, trait_fn_id: DefId, ty: Ty },
    /// Unable to find an item in a primitive type.
    MissingPrimitiveItem { base: Ty, unresolved: String },
    /// Error triggered when the identifier points to an item with unexpected type.
    UnexpectedType { tcx: TyCtxt<'tcx>, item: DefId, expected: &'static str },
    /// Error triggered when the identifier is not currently supported.
    UnsupportedPath { kind: &'static str },
    /// Items cannot be resolved in this self type (e.g. a function pointer).
    UnsupportedSelfType { ty: Ty },
    /// Trait-level const generic arguments are not supported.
    UnsupportedTraitConstGenerics,
}

impl fmt::Debug for ResolveError<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        std::fmt::Display::fmt(self, f)
    }
}

impl fmt::Display for ResolveError<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ResolveError::ExtraSuper => {
                write!(f, "there are too many leading `super` keywords")
            }
            ResolveError::AmbiguousGlob { tcx, base, name, candidates } => {
                let location = description(*tcx, *base);
                write!(
                    f,
                    "`{name}` is ambiguous because of multiple glob imports in {location}. Found:\n{}",
                    candidates
                        .iter()
                        .map(|def_id| tcx.def_path_str(*def_id))
                        .intersperse("\n".to_string())
                        .collect::<String>()
                )
            }
            ResolveError::AmbiguousPartialPath { tcx, base, name, candidates } => {
                let location = description(*tcx, *base);
                write!(
                    f,
                    "there are multiple implementations of {name} in {location}. Found:\n{}",
                    candidates
                        .iter()
                        .map(|def_id| tcx.def_path_str(*def_id))
                        .intersperse("\n".to_string())
                        .collect::<String>()
                )
            }
            ResolveError::InvalidGenericArguments { reason } => {
                write!(f, "invalid generic arguments: {reason}")
            }
            ResolveError::InvalidPath { msg } => write!(f, "{msg}"),
            ResolveError::UnexpectedType { tcx, item: def_id, expected } => write!(
                f,
                "expected {expected}, found {} `{}`",
                tcx.def_kind(*def_id).descr(*def_id),
                tcx.def_path_str(*def_id)
            ),
            ResolveError::MissingItem { tcx, base, unresolved } => {
                let def_desc = description(*tcx, *base);
                write!(f, "unable to find `{unresolved}` inside {def_desc}")
            }
            ResolveError::MissingTraitImpl { tcx, trait_fn_id, ty } => {
                let def_desc = description(*tcx, *trait_fn_id);
                write!(f, "unable to find implementation of {def_desc} for {ty}")
            }
            ResolveError::MissingPrimitiveItem { base, unresolved } => {
                write!(f, "unable to find `{unresolved}` inside `{base}`")
            }
            ResolveError::UnsupportedPath { kind } => {
                write!(f, "Kani currently cannot resolve {kind}")
            }
            ResolveError::UnsupportedSelfType { ty } => {
                write!(f, "Kani currently cannot resolve items in self type `{ty}`")
            }
            ResolveError::UnsupportedTraitConstGenerics => {
                write!(f, "Kani currently cannot resolve trait-level const generic arguments")
            }
        }
    }
}

/// The segments of a path.
type Segments = Vec<PathSegment>;

/// A path consisting of a starting point, any PathArguments for that starting point, and a bunch of segments. If `base`
/// matches `Base::LocalModule { id: _, may_be_external_path : true }`, then
/// `segments` cannot be empty.
#[derive(Debug, Hash)]
struct Path {
    pub base: DefId,
    pub base_path_args: PathArguments,
    pub segments: Segments,
}

/// Identifier for the top module of the crate.
const CRATE: &str = "crate";
/// Identifier for the current module.
const SELF: &str = "self";
/// Identifier for the parent of the current module.
const SUPER: &str = "super";

/// Takes a string representation of a path and turns it into a `Path` data
/// structure, resolving prefix qualifiers (like `crate`, `self`, etc.) along the way.
fn resolve_prefix<'tcx>(
    tcx: TyCtxt<'tcx>,
    current_module: LocalDefId,
    path: &syn::Path,
) -> Result<Path, ResolveError<'tcx>> {
    debug!(?path, ?current_module, "resolve_prefix");

    // Split the string into segments separated by `::`. Trim the whitespace
    // since path strings generated from macros sometimes add spaces around
    // `::`.
    let mut segments = path.segments.iter();

    // Resolve qualifiers `crate`, initial `::`, and `self`. The qualifier
    // `self` may be followed be `super` (handled below).
    match (path.leading_colon, segments.next()) {
        // Leading `::` indicates that the path points to an item inside an external crate.
        (Some(_), Some(segment)) => {
            // Skip root and get the external crate from the name that follows `::`.
            let next_name = segment.ident.to_string();
            let result = resolve_external(tcx, &next_name);
            if let Some(def_id) = result {
                Ok(Path {
                    base: def_id,
                    base_path_args: segment.arguments.clone(),
                    segments: segments.cloned().collect(),
                })
            } else {
                Err(ResolveError::MissingItem {
                    tcx,
                    base: current_module.to_def_id(),
                    unresolved: next_name,
                })
            }
        }
        // Path with `::` alone is invalid.
        (Some(_), None) => {
            Err(ResolveError::InvalidPath { msg: "expected identifier after `::`".to_string() })
        }
        // Path starting with `crate::`.
        (None, Some(segment)) if segment.ident == CRATE => {
            // Find the module at the root of the crate.
            let current_module_hir_id = tcx.local_def_id_to_hir_id(current_module);
            let crate_root = match tcx.hir_parent_iter(current_module_hir_id).last() {
                None => current_module,
                Some((hir_id, _)) => hir_id.owner.def_id,
            };
            Ok(Path {
                base: crate_root.to_def_id(),
                base_path_args: segment.arguments.clone(),
                segments: segments.cloned().collect(),
            })
        }
        // Path starting with "self::"
        (None, Some(segment)) if segment.ident == SELF => {
            resolve_super(tcx, current_module, segments.peekable())
        }
        // Path starting with "super::"
        (None, Some(segment)) if segment.ident == SUPER => {
            resolve_super(tcx, current_module, path.segments.iter().peekable())
        }
        // Path starting with a primitive, such as "u8::"
        (None, Some(segment)) if type_resolution::is_primitive(&segment) => {
            let syn_ty = syn::parse2(segment.to_token_stream()).unwrap();
            let ty = type_resolution::resolve_ty(tcx, current_module, &syn_ty)?;
            resolve_in_primitive(tcx, ty, segments)
        }
        (None, Some(segment)) => {
            // No special key word was used. Try local first otherwise try external name.
            let next_name = segment.ident.to_string();
            let def_id =
                resolve_in_module(tcx, current_module.to_def_id(), &next_name).or_else(|err| {
                    if matches!(err, ResolveError::MissingItem { .. }) {
                        // Only try external if we couldn't find anything.
                        resolve_external(tcx, &next_name).ok_or(err)
                    } else {
                        Err(err)
                    }
                })?;
            Ok(Path {
                base: def_id,
                base_path_args: segment.arguments.clone(),
                segments: segments.cloned().collect(),
            })
        }
        _ => {
            unreachable!("Empty path: `{path:?}`")
        }
    }
}

/// Pop up the module stack until we account for all the `super` prefixes.
/// This method will error out if it tries to backtrace from the root crate.
fn resolve_super<'tcx, 'a, I>(
    tcx: TyCtxt,
    current_module: LocalDefId,
    mut segments: Peekable<I>,
) -> Result<Path, ResolveError<'tcx>>
where
    I: Iterator<Item = &'a PathSegment>,
{
    let current_module_hir_id = tcx.local_def_id_to_hir_id(current_module);
    let mut parents = tcx.hir_parent_iter(current_module_hir_id);
    let mut base_module = current_module;
    while segments.next_if(|segment| segment.ident == SUPER).is_some() {
        if let Some((parent, _)) = parents.next() {
            debug!("parent: {parent:?}");
            base_module = parent.owner.def_id;
        } else {
            return Err(ResolveError::ExtraSuper);
        }
    }
    debug!("base: {base_module:?}");
    Ok(Path {
        base: base_module.to_def_id(),
        base_path_args: PathArguments::None,
        segments: segments.cloned().collect(),
    })
}

/// Resolves an external crate name.
fn resolve_external(tcx: TyCtxt, name: &str) -> Option<DefId> {
    debug!(?name, "resolve_external");
    tcx.used_crates(()).iter().find_map(|crate_num| {
        let crate_name = tcx.crate_name(*crate_num);
        if crate_name.as_str() == name {
            Some(DefId { index: CRATE_DEF_INDEX, krate: *crate_num })
        } else {
            None
        }
    })
}

/// Resolves a path relative to a foreign module.
fn resolve_in_foreign_module(tcx: TyCtxt, foreign_mod: DefId, name: &str) -> Option<DefId> {
    debug!(?name, ?foreign_mod, "resolve_in_foreign_module");
    tcx.module_children(foreign_mod)
        .iter()
        .find_map(|item| if item.ident.as_str() == name { item.res.opt_def_id() } else { None })
}

/// Scan all traits in the local crate to check if any of their associated items match `name`.
/// If so, check if `ty` implements the trait, and return a match if so.
fn resolve_in_any_trait<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty, name: &str) -> Option<FnResolution> {
    let matches: Vec<FnResolution> = rustc_public::all_trait_decls()
        .into_iter()
        .filter_map(|trait_def| {
            resolve_in_trait_def_stable(tcx, trait_def, name).ok().and_then(|item| {
                // No current_module or trait_args needed: this path resolves
                // unqualified method names (e.g., `x.foo()`), not user-specified
                // `<Type as Trait<T>>::method` syntax.
                resolve_in_trait_impl(
                    tcx,
                    None,
                    ty,
                    rustc_internal::internal(tcx, item.def_id.def_id()),
                    None,
                )
                .ok()
            })
        })
        .collect();
    debug!(?name, ?ty, ?matches, "resolve_in_any_trait");
    if matches.len() == 1 { Some(matches[0]) } else { None }
}

/// Resolves a trait method implementation by checking if there exists an Instance of the trait method for `ty`.
/// This is distinct from `resolve_in_trait_def`: that function checks if the associated function is defined for the trait,
/// while this function checks if it's implemented for `ty`.
fn resolve_in_trait_impl<'tcx>(
    tcx: TyCtxt<'tcx>,
    current_module: Option<LocalDefId>,
    ty: Ty,
    trait_fn_id: DefId,
    trait_args: Option<&syn::AngleBracketedGenericArguments>,
) -> Result<FnResolution, ResolveError<'tcx>> {
    debug!(?ty, ?trait_args, "resolve_in_trait_impl");
    // A const-generic self type would reach `Instance::resolve` below with a free const
    // parameter (this resolver does not instantiate const arguments) and ICE. Reject it first.
    if let TyKind::RigidTy(RigidTy::Adt(_, self_args)) = ty.kind() {
        let has_const = self_args.0.iter().any(|arg| matches!(arg, GenericArgKind::Const(_)));
        if has_const {
            return Err(ResolveError::UnsupportedPath { kind: "const generic arguments" });
        }
    }
    // Given the `FnDef` of the *definition* of the trait method, see if there exists an Instance
    // that implements that method for `ty`.
    let trait_fn_fn_def = stable_fn_def(tcx, trait_fn_id).unwrap();

    // Build generic args: Self type + any trait generic parameters (e.g., T in Convert<T>).
    let mut args = vec![GenericArgKind::Type(ty)];
    if let Some(syn_args) = trait_args {
        let Some(module) = current_module else {
            return Err(ResolveError::UnsupportedPath {
                kind: "stub resolution requires generic trait arguments to have a known module context",
            });
        };
        for arg in &syn_args.args {
            match arg {
                syn::GenericArgument::Type(syn_ty) => {
                    let resolved_ty = type_resolution::resolve_ty(tcx, module, syn_ty)?;
                    args.push(GenericArgKind::Type(resolved_ty));
                }
                syn::GenericArgument::Const(_) => {
                    return Err(ResolveError::UnsupportedTraitConstGenerics);
                }
                syn::GenericArgument::Lifetime(_) => {
                    // Erased lifetime slots are restored from the declaration below.
                }
                _ => {
                    return Err(ResolveError::UnsupportedPath {
                        kind: "associated type/const constraints in trait stubs",
                    });
                }
            }
        }
    }
    // Fill trait defaults before appending the method's own generic arguments.
    let mut supplied = args.into_iter().map(|arg| rustc_internal::internal(tcx, arg));
    let mut trait_args = Vec::new();
    for param in &tcx.generics_of(tcx.parent(trait_fn_id)).own_params {
        let arg = match param.kind {
            GenericParamDefKind::Lifetime => tcx.lifetimes.re_erased.into(),
            GenericParamDefKind::Type { .. } => supplied
                .next()
                .or_else(|| {
                    param.default_value(tcx).map(|default| {
                        default.instantiate(tcx, &trait_args[..]).skip_normalization()
                    })
                })
                .ok_or_else(|| ResolveError::InvalidGenericArguments {
                    reason: format!("missing required trait type argument `{}`", param.name),
                })?,
            GenericParamDefKind::Const { .. } => {
                return Err(ResolveError::UnsupportedTraitConstGenerics);
            }
        };
        trait_args.push(arg);
    }
    if supplied.next().is_some() {
        return Err(ResolveError::InvalidGenericArguments {
            reason: "too many trait type arguments".to_string(),
        });
    }
    let mut args: Vec<_> =
        trait_args.into_iter().map(|arg| rustc_internal::stable(arg.kind())).collect();

    // Include the method's own generic parameters when selecting its implementation.
    let generics = tcx.generics_of(trait_fn_id);
    let identity_ty = rustc_internal::stable(tcx.type_of(trait_fn_id)).value;
    let TyKind::RigidTy(RigidTy::FnDef(_, identity_args)) = identity_ty.kind() else {
        unreachable!("Expected a trait method function type")
    };
    args.extend(identity_args.0.iter().skip(generics.parent_count).cloned());
    let desired_generic_args = ctor_args_with_lifetimes(tcx, trait_fn_id, &GenericArgs(args))
        .ok_or_else(|| ResolveError::InvalidGenericArguments {
            reason: "arguments do not match the method's generic parameter layout".to_string(),
        })?;
    let exists = Instance::resolve(trait_fn_fn_def, &desired_generic_args);

    // If such an Instance exists, return *its* FnDef (i.e., the FnDef inside the impl block for this `ty`)
    exists.map_or(Err(ResolveError::MissingTraitImpl { tcx, trait_fn_id, ty }), |inst| {
        let impl_id = rustc_internal::internal(tcx, inst.def.def_id());
        Ok(FnResolution::FnImpl { def: stable_fn_def(tcx, impl_id).unwrap(), ty })
    })
}

/// Generates a more friendly string representation of a def_id including kind and name.
/// (the default representation for the crate root is the empty string).
fn description(tcx: TyCtxt, def_id: DefId) -> String {
    let def_kind = tcx.def_kind(def_id);
    let kind_name = def_kind.descr(def_id);
    if def_id.is_crate_root() {
        format!("{kind_name} `{}`", tcx.crate_name(LOCAL_CRATE))
    } else {
        format!("{kind_name} `{}`", tcx.def_path_str(def_id))
    }
}

/// The possible result of trying to resolve the name relative to a local module.
enum RelativeResolution {
    /// Return the item that user requested.
    Found(DefId),
    /// Return all globs that may define the item requested.
    Globs(Vec<Res>),
}

/// Resolves a path relative to a local module.
fn resolve_relative(tcx: TyCtxt, current_module: LocalModId, name: &str) -> RelativeResolution {
    debug!(?name, ?current_module, "resolve_relative");

    let mut glob_imports = vec![];
    let mut foreign_items = vec![];
    // Note: `find_map` short-circuits on `Some`, but the `ForeignMod` branch
    // always returns `None`, so foreign items are always collected even if
    // `find_map` returns early from a different branch. This is intentional:
    // direct module items take precedence over foreign items.
    let result = tcx.hir_module_free_items(current_module).find_map(|item_id| {
        let item = tcx.hir_item(item_id);
        // A `use` item is one tree of imports (`use a::{b, c::{d, *}}`), so look for `name`, and
        // collect globs, at every level of it.
        if let ItemKind::Use(tree) = item.kind {
            let mut found = None;
            visit_use_tree(&tree, &mut |tree| match tree.kind {
                UseKind::Single(ident) if found.is_none() && ident.as_str() == name => {
                    found =
                        tree.prefix.res.present_items().filter_map(|res| res.opt_def_id()).next();
                }
                // Do not immediately try to resolve the path using this glob,
                // since paths resolved via non-globs take precedence.
                UseKind::Glob => glob_imports.extend(tree.prefix.res.present_items()),
                UseKind::Single(_) | UseKind::Nested { .. } => {}
            });
            return found;
        }
        if item.kind.ident().is_some_and(|ident| ident.as_str() == name) {
            match item.kind {
                ItemKind::ExternCrate(orig_name, _) => resolve_external(
                    tcx,
                    orig_name.as_ref().map(|sym| sym.as_str()).unwrap_or(name),
                ),
                _ => Some(item.owner_id.def_id.to_def_id()),
            }
        } else {
            // Collect foreign items declared inside `extern` blocks so we can
            // search them if the name is not found as a direct module item.
            // This handles `extern "C" { fn foo(); }` where `foo` is a child
            // of the ForeignMod, not a top-level module item. (fixes #2686, #2673)
            if let ItemKind::ForeignMod { items, .. } = item.kind {
                for foreign_item in items {
                    let fi = tcx.hir_foreign_item(*foreign_item);
                    if fi.ident.as_str() == name {
                        foreign_items.push(fi.owner_id.def_id.to_def_id());
                    }
                }
            }
            None
        }
    });
    if let Some(def_id) = result {
        return RelativeResolution::Found(def_id);
    }
    // Take the first matching foreign item. If multiple `extern` blocks declare
    // functions with the same name, that is a user error (rustc would reject it
    // as a duplicate symbol), so we don't need ambiguity diagnostics here.
    if let Some(def_id) = foreign_items.into_iter().next() {
        return RelativeResolution::Found(def_id);
    }
    RelativeResolution::Globs(glob_imports)
}

/// Call `f` on `tree` and on every tree nested in it. Since nightly-2026-10-06, rustc keeps
/// `use a::{b, c}` as one HIR item holding a tree of imports, where it used to lower it to one item
/// per imported name (rust-lang/rust#161349), so every level has to be visited.
fn visit_use_tree<'hir>(tree: &UseTree<'hir>, f: &mut impl FnMut(&UseTree<'hir>)) {
    f(tree);
    if let UseKind::Nested { items } = tree.kind {
        for (nested, ..) in items {
            visit_use_tree(nested, f);
        }
    }
}

/// Resolves a path relative to a local or foreign module.
/// For local modules, if no module item matches the name we also have to traverse the list of glob
/// imports. For foreign modules, that list should've been flatten already.
fn resolve_in_module<'tcx>(
    tcx: TyCtxt<'tcx>,
    current_module: DefId,
    name: &str,
) -> Result<DefId, ResolveError<'tcx>> {
    match current_module.as_local() {
        None => resolve_in_foreign_module(tcx, current_module, name).ok_or_else(|| {
            ResolveError::MissingItem { tcx, base: current_module, unresolved: name.to_string() }
        }),
        Some(local_id) => {
            let result = resolve_relative(tcx, LocalModId::new_unchecked(local_id), name);
            match result {
                RelativeResolution::Found(def_id) => Ok(def_id),
                RelativeResolution::Globs(globs) => {
                    resolve_in_glob_uses(tcx, local_id, globs, name)
                }
            }
        }
    }
}

/// Resolves a path by exploring glob use statements.
/// Note that there could be loops in glob use statements, so we need to track modules that have
/// been visited.
fn resolve_in_glob_uses<'tcx>(
    tcx: TyCtxt<'tcx>,
    current_module: LocalDefId,
    mut glob_resolutions: Vec<Res>,
    name: &str,
) -> Result<DefId, ResolveError<'tcx>> {
    let mut visited = HashSet::<Res>::default();
    let mut matches = vec![];
    while let Some(res) = glob_resolutions.pop() {
        if !visited.contains(&res) {
            visited.insert(res);
            let result = resolve_in_glob_use(tcx, &res, name);
            match result {
                RelativeResolution::Found(def_id) => matches.push(def_id),
                RelativeResolution::Globs(mut other_globs) => {
                    glob_resolutions.append(&mut other_globs)
                }
            }
        }
    }
    match matches.len() {
        0 => Err(ResolveError::MissingItem {
            tcx,
            base: current_module.to_def_id(),
            unresolved: name.to_string(),
        }),
        1 => Ok(matches.pop().unwrap()),
        _ => Err(ResolveError::AmbiguousGlob {
            tcx,
            base: current_module.to_def_id(),
            name: name.to_string(),
            candidates: matches,
        }),
    }
}

/// Resolves a path by exploring a glob use statement.
fn resolve_in_glob_use(tcx: TyCtxt, res: &Res, name: &str) -> RelativeResolution {
    if let Res::Def(DefKind::Mod, def_id) = res {
        if let Some(local_id) = def_id.as_local() {
            resolve_relative(tcx, LocalModId::new_unchecked(local_id), name)
        } else {
            resolve_in_foreign_module(tcx, *def_id, name)
                .map_or(RelativeResolution::Globs(vec![]), RelativeResolution::Found)
        }
    } else {
        // This shouldn't happen. Only module imports can use globs.
        RelativeResolution::Globs(vec![])
    }
}

/// Resolves a function in a user type (non-primitive).
fn resolve_in_user_type<'tcx, 'a, I>(
    tcx: TyCtxt<'tcx>,
    ty: Ty,
    mut segments: I,
) -> Result<DefId, ResolveError<'tcx>>
where
    I: Iterator<Item = &'a PathSegment>,
{
    let def_id = match ty.kind() {
        TyKind::RigidTy(rigid_ty) => match rigid_ty {
            RigidTy::Adt(def, _) => rustc_internal::internal(tcx, def.def_id()),
            RigidTy::Foreign(_) => {
                return Err(ResolveError::UnsupportedPath { kind: "foreign type" });
            }
            RigidTy::Dynamic(..) => {
                return Err(ResolveError::UnsupportedPath { kind: "trait object self type" });
            }
            _ => return Err(ResolveError::UnsupportedSelfType { ty }),
        },
        TyKind::Alias(_, _) => return Err(ResolveError::UnsupportedPath { kind: "alias" }),
        TyKind::Param(_) | TyKind::Bound(_, _) => {
            // Name resolution can not resolve in a parameter or bound.
            unreachable!()
        }
    };
    let Some(name) = segments.next() else { unreachable!() };
    if segments.next().is_some() {
        Err(ResolveError::UnexpectedType { tcx, item: def_id, expected: "module" })
    } else {
        resolve_in_type_def(tcx, def_id, &PathArguments::None, &name.ident.to_string())
    }
}

fn generic_args_to_string<T: ToTokens>(args: &T) -> String {
    args.to_token_stream().to_string().chars().filter(|c| !c.is_whitespace()).collect::<String>()
}

/// Resolves a function in a type given its `def_id`.
fn resolve_in_type_def<'tcx>(
    tcx: TyCtxt<'tcx>,
    type_id: DefId,
    base_path_args: &PathArguments,
    name: &str,
) -> Result<DefId, ResolveError<'tcx>> {
    debug!(?name, ?type_id, "resolve_in_type_def");
    // Try the inherent `impl` blocks (i.e., non-trait `impl`s).
    let candidates: Vec<DefId> = tcx
        .inherent_impls(type_id)
        .iter()
        .flat_map(|impl_id| tcx.associated_item_def_ids(*impl_id))
        .cloned()
        .filter(|item| is_item_name(tcx, *item, name))
        .collect();

    match candidates.len() {
        0 => {
            // Try to find the method in any trait implementation
            let ty = rustc_internal::stable(tcx.type_of(type_id)).value;
            resolve_in_any_trait(tcx, ty, name)
                .map(|res| rustc_internal::internal(tcx, res.def().def_id()))
                .ok_or_else(|| ResolveError::MissingItem {
                    tcx,
                    base: type_id,
                    unresolved: name.to_string(),
                })
        }
        1 => Ok(candidates[0]),
        _ => {
            let invalid_path_err = |generic_args, candidates: Vec<DefId>| -> ResolveError {
                ResolveError::InvalidPath {
                    msg: format!(
                        "the generic arguments {} are invalid. The available implementations are: \n{}",
                        generic_args,
                        candidates
                            .iter()
                            .map(|def_id| tcx.def_path_str(*def_id))
                            .intersperse("\n".to_string())
                            .collect::<String>()
                    ),
                }
            };
            // If there are multiple implementations, we need generic arguments on the base type to refine our options.
            match base_path_args {
                // If there aren't such arguments, report the ambiguity.
                PathArguments::None => Err(ResolveError::AmbiguousPartialPath {
                    tcx,
                    name: name.into(),
                    base: type_id,
                    candidates,
                }),
                // Otherwise, use the provided generic arguments to refine our options.
                PathArguments::AngleBracketed(args) => {
                    let generic_args = generic_args_to_string(&args);
                    let refined_candidates: Vec<DefId> = candidates
                        .iter()
                        .cloned()
                        .filter(|item| {
                            is_item_name_with_generic_args(tcx, *item, &generic_args, name)
                        })
                        .collect();
                    match refined_candidates.len() {
                        0 => Err(invalid_path_err(&generic_args, candidates)),
                        1 => Ok(refined_candidates[0]),
                        // Item paths differ past the base type, so more than one match
                        // should not happen — but the comparison is normalization-based,
                        // so report the ambiguity (with the still-colliding candidates)
                        // rather than crashing the compiler.
                        _ => Err(ResolveError::AmbiguousPartialPath {
                            tcx,
                            name: name.into(),
                            base: type_id,
                            candidates: refined_candidates,
                        }),
                    }
                }
                PathArguments::Parenthesized(args) => {
                    Err(invalid_path_err(&generic_args_to_string(args), candidates))
                }
            }
        }
    }
}

/// Resolves a function in a trait definition.
fn resolve_in_trait_def_stable<'tcx>(
    tcx: TyCtxt<'tcx>,
    trait_def: TraitDef,
    name: &str,
) -> Result<AssocItem, ResolveError<'tcx>> {
    debug!(?name, ?trait_def, "resolve_in_trait_def_stable");
    let trait_def_def_id = rustc_internal::internal(tcx, trait_def.def_id());
    let missing_item_err =
        || ResolveError::MissingItem { tcx, base: trait_def_def_id, unresolved: name.to_string() };
    // Look for the given name in the list of associated items for the trait definition.
    trait_def
        .associated_items()
        .into_iter()
        .find(|item| {
            let item_def_id = rustc_internal::internal(tcx, item.def_id.def_id());
            is_item_name(tcx, item_def_id, name)
        })
        .ok_or_else(missing_item_err)
}

/// Resolves a function in a trait definition.
/// TODO: remove this function in favor of `resolve_in_trait_def_stable`, c.f. https://github.com/model-checking/kani/issues/4252
fn resolve_in_trait_def<'tcx>(
    tcx: TyCtxt<'tcx>,
    trait_id: DefId,
    name: &str,
) -> Result<DefId, ResolveError<'tcx>> {
    debug!(?name, ?trait_id, "resolve_in_trait_def");
    let missing_item_err =
        || ResolveError::MissingItem { tcx, base: trait_id, unresolved: name.to_string() };
    let trait_def = tcx.trait_def(trait_id);
    // Look for the given name in the list of associated items for the trait definition.
    tcx.associated_item_def_ids(trait_def.def_id)
        .iter()
        .copied()
        .find(|item| is_item_name(tcx, *item, name))
        .ok_or_else(missing_item_err)
}

/// Resolves a primitive type function.
///
/// This function assumes that `ty` is a primitive.
fn resolve_in_primitive<'tcx, 'a, I>(
    tcx: TyCtxt<'tcx>,
    ty: Ty,
    mut segments: I,
) -> Result<Path, ResolveError<'tcx>>
where
    I: Iterator<Item = &'a PathSegment>,
{
    if let Some(next) = segments.next() {
        let name = next.ident.to_string();
        debug!(?name, ?ty, "resolve_in_primitive");
        let internal_ty = rustc_internal::internal(tcx, ty);
        let simple_ty =
            fast_reject::simplify_type(tcx, internal_ty, TreatParams::InstantiateWithInfer)
                .unwrap();
        let impls = tcx.incoherent_impls(simple_ty);
        // Find the primitive impl.
        let item = impls
            .iter()
            .find_map(|item_impl| {
                tcx.associated_item_def_ids(*item_impl)
                    .iter()
                    .copied()
                    .find(|item| is_item_name(tcx, *item, &name))
            })
            .or_else(|| {
                resolve_in_any_trait(tcx, ty, &name)
                    .map(|res| rustc_internal::internal(tcx, res.def().def_id()))
            })
            .ok_or_else(|| ResolveError::MissingPrimitiveItem {
                base: ty,
                unresolved: name.to_string(),
            })?;
        Ok(Path {
            base: item,
            base_path_args: PathArguments::None,
            segments: segments.cloned().collect(),
        })
    } else {
        Err(ResolveError::InvalidPath { msg: format!("Unexpected primitive type `{ty}`") })
    }
}

fn is_item_name(tcx: TyCtxt, item: DefId, name: &str) -> bool {
    let item_path = tcx.def_path_str(item);
    let last = item_path.split("::").last().unwrap();
    last == name
}

/// Use this when we don't just care about the item name matching (c.f. is_item_name),
/// but also if the generic arguments are the same, e.g. <u32>::unchecked_add.
fn is_item_name_with_generic_args(
    tcx: TyCtxt,
    item: DefId,
    generic_args: &str,
    name: &str,
) -> bool {
    let item_path = tcx.def_path_str(item);
    last_two_items_of_path_match(&item_path, generic_args, name)
}

/// True if `s` has a `,` at bracket depth 0 (a tuple/list separator, not one nested
/// inside `<...>` or `(...)`). Whitespace-independent.
fn has_top_level_comma(s: &str) -> bool {
    let mut depth = 0i32;
    for c in s.chars() {
        match c {
            '<' | '(' => depth += 1,
            '>' | ')' => depth -= 1,
            ',' if depth == 0 => return true,
            _ => {}
        }
    }
    false
}

/// Normalizes one side of a `::<args>::name` comparison string: redundant trait-object
/// parens are stripped from each TOP-LEVEL generic argument and all whitespace is
/// removed, so the parenthesized rendering `def_path_str` uses and the bare spelling a
/// user writes compare equal in either impl location. A trait object nested inside
/// another argument keeps its rendered parens (a residual the semantic rewrite removes).
fn normalized_last_two(s: &str) -> String {
    let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    let Some((head, name)) = s.rsplit_once("::") else { return s };
    let Some((prefix, rest)) = head.split_once('<') else { return s };
    let Some(args) = rest.strip_suffix('>') else { return s };
    format!("{prefix}<{}>::{name}", strip_redundant_parens(args))
}

// This is just a helper function for is_item_name_with_generic_args.
// It's in a separate function so we can unit-test it without a mock TyCtxt or DefIds.
fn last_two_items_of_path_match(item_path: &str, generic_args: &str, name: &str) -> bool {
    let mut angle_bracket_depth = 0;
    let mut parts = Vec::new();
    let mut part_start = 0;
    // `i` is a byte offset, so the previous character is carried from the last
    // iteration rather than re-counted with `chars().nth` (a char count, which
    // desyncs on multibyte paths and made the slices below panic or mis-split).
    let mut prev = None;

    for (i, c) in item_path.char_indices() {
        match c {
            '<' => {
                angle_bracket_depth += 1;
            }
            '>' => {
                angle_bracket_depth -= 1;
            }
            ':' if angle_bracket_depth == 0 && prev == Some(':') => {
                if part_start < i {
                    // `i - 1` is the first colon of `::` (ASCII, one byte), so this
                    // byte slice always ends on a char boundary.
                    parts.push(&item_path[part_start..i - 1]);
                }
                part_start = i + 1;
            }
            _ => {}
        }
        prev = Some(c);
    }
    parts.push(&item_path[part_start..]);

    if parts.len() < 2 {
        return false;
    }

    let actual_last_two =
        format!("{}{}{}{}", "::", parts[parts.len() - 2], "::", parts[parts.len() - 1]);

    let last_two = format!("{}{}{}", generic_args, "::", name);

    // The last two components of the item_path should be the same as
    // ::{generic_args}::{name}. Both sides are normalized identically (redundant
    // trait-object parens stripped from top-level arguments, whitespace removed), so the
    // parenthesized rendering def_path_str uses and the bare spelling a user writes match
    // in either impl location.
    let normalized_query = normalized_last_two(&last_two);
    if normalized_query == normalized_last_two(&actual_last_two) {
        return true;
    }

    // A method whose impl block lives outside its self type's home module is rendered
    // by def_path_str as `<impl path::to::Type<Args>>` instead of `Type::<Args>`; unwrap
    // that form and retry against Args through the same normalization (so either paren
    // spelling matches in either impl location).
    if let Some(self_type_args) = impl_self_type_generic_args(parts[parts.len() - 2]) {
        let unwrapped_last_two = format!("::<{}>::{}", self_type_args, parts[parts.len() - 1]);
        return normalized_query == normalized_last_two(&unwrapped_last_two);
    }

    false
}

/// If `part` is the `<impl SELF_TYPE>` form def_path_str uses for a method whose impl
/// block lives outside SELF_TYPE's home module, returns the bracket-balanced contents
/// of SELF_TYPE's outermost `<...>` (its generic arguments). `None` if `part` isn't
/// that form, SELF_TYPE isn't generic, or its generic list can't be parsed by bracket
/// counting (e.g. an argument contains `->`).
fn impl_self_type_generic_args(part: &str) -> Option<&str> {
    let self_type = part.strip_prefix("<impl ")?.strip_suffix('>')?;
    let start = self_type.find('<')?;
    let mut depth = 0;
    for (i, c) in self_type[start..].char_indices() {
        match c {
            '<' => depth += 1,
            '>' => {
                depth -= 1;
                if depth == 0 {
                    // A close before the final char means bracket counting mis-parsed
                    // the list (e.g. the `>` of a fn-pointer's `->`): decline.
                    if start + i == self_type.len() - 1 {
                        return Some(&self_type[start + 1..start + i]);
                    }
                    return None;
                }
            }
            _ => {}
        }
    }
    None
}

/// Splits a `,`-separated generic-argument list on its top-level commas and strips one
/// layer of parens from any top-level argument whose interior has no top-level comma —
/// the redundant grouping def_path_str adds around a trait-object bound (`(dyn …)`).
/// Tuple-type parens (a top-level comma) are semantic and preserved. Lists containing
/// `->` are returned unchanged.
fn strip_redundant_parens(args: &str) -> String {
    // `->` (fn-pointer / `Fn`-sugar renderings) would corrupt the depth counting
    // below; skip normalization for such lists.
    if args.contains("->") {
        return args.to_string();
    }

    let mut depth = 0i32;
    let mut parts = Vec::new();
    let mut part_start = 0;

    for (i, c) in args.char_indices() {
        match c {
            '<' | '(' => depth += 1,
            '>' | ')' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(&args[part_start..i]);
                part_start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&args[part_start..]);

    parts
        .into_iter()
        .map(|part| {
            // The top-level split leaves the ", " separator's space on every part
            // after the first; trim so the paren check sees the argument itself.
            let part = part.trim();
            // A fully-parenthesized argument whose interior has no top-level comma is
            // redundant grouping def_path_str adds around a trait-object bound
            // (`(dyn Any + 'static)`); the user writes it bare. A top-level comma means a
            // tuple type, whose parens are semantic and must stay. Whitespace-independent,
            // so it matches whether or not the caller pre-stripped spaces.
            if fully_parenthesized(part) && !has_top_level_comma(&part[1..part.len() - 1]) {
                &part[1..part.len() - 1]
            } else {
                part
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// Whether `s` starts with `(`, ends with `)`, and that opening paren's match is the
/// closing one at the end (as opposed to e.g. `(a)(b)`, which is wrapped but not by a
/// single pair).
fn fully_parenthesized(s: &str) -> bool {
    if !s.starts_with('(') || !s.ends_with(')') {
        return false;
    }
    let mut depth = 0i32;
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return i == s.len() - 1;
                }
            }
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    mod simple_last_two_items_of_path_match {
        use crate::kani_middle::resolve::{
            impl_self_type_generic_args, last_two_items_of_path_match, strip_redundant_parens,
        };

        #[test]
        fn length_one_item_prefix() {
            let generic_args = "::<u32>";
            let name = "unchecked_add";
            let item_path = format!("NonZero{generic_args}::{name}");
            assert!(last_two_items_of_path_match(&item_path, generic_args, name))
        }

        #[test]
        fn length_three_item_prefix() {
            let generic_args = "::<u32>";
            let name = "unchecked_add";
            let item_path = format!("core::num::NonZero{generic_args}::{name}");
            assert!(last_two_items_of_path_match(&item_path, generic_args, name))
        }

        #[test]
        fn wrong_generic_arg() {
            let generic_args = "::<u64>";
            let name = "unchecked_add";
            let item_path = format!("core::num::NonZero{}::{}", "::<u32>", name);
            assert!(!last_two_items_of_path_match(&item_path, generic_args, name))
        }

        #[test]
        fn generic_args_with_segmented_params() {
            let generic_args = "::<core::mem::MaybeUninit<T>,A>";
            let name = "assume_init";
            let item_path = format!("rc::Rc{}::{}", "::<core::mem::MaybeUninit<T>, A>", name);
            assert!(last_two_items_of_path_match(&item_path, generic_args, name))
        }

        // When a method's impl block lives outside its self type's home module (e.g. the
        // dyn-self `downcast_unchecked` impls in alloc's boxed::convert vs. boxed::Box),
        // def_path_str renders it as `<impl path::Type<Args>>` instead of `Type::<Args>`,
        // with the trait-object bound additionally wrapped in redundant parens.
        #[test]
        fn impl_self_type_dyn_args_match() {
            let generic_args = "::<dyn core::any::Any + 'static, A>";
            let name = "downcast_unchecked";
            let item_path = format!(
                "boxed::convert::<impl boxed::Box<(dyn core::any::Any + 'static), A>>::{name}"
            );
            assert!(last_two_items_of_path_match(&item_path, generic_args, name))
        }

        #[test]
        fn impl_self_type_dyn_args_mismatch() {
            let generic_args = "::<dyn core::any::Any, A>";
            let name = "downcast_unchecked";
            let item_path = format!(
                "boxed::convert::<impl boxed::Box<(dyn core::any::Any + 'static), A>>::{name}"
            );
            assert!(!last_two_items_of_path_match(&item_path, generic_args, name))
        }

        // Unlike a trait-object bound, a tuple type's parens are semantic, not disambiguation
        // wrapping: `S<(u32, u64), A>` has two generic args (a tuple, and A), not three. The
        // bare, unparenthesized spelling must not falsely match; the user can still spell the
        // tuple with parens to match how def_path_str renders it.
        #[test]
        fn impl_self_type_tuple_args_not_stripped() {
            let name = "method";
            let item_path = format!("m::<impl m::S<(u32, u64), A>>::{name}");
            assert!(!last_two_items_of_path_match(&item_path, "::<u32, u64, A>", name));
            assert!(last_two_items_of_path_match(&item_path, "::<(u32, u64), A>", name));
        }

        // A non-generic self type outside its home module (`<impl m::S>`, no `<...>` on S)
        // has no generic args to refine against, so the fallback must not spuriously match.
        #[test]
        fn impl_self_type_non_generic_no_fallback() {
            let generic_args = "::<u32>";
            let name = "method";
            let item_path = format!("m::<impl m::S>::{name}");
            assert!(!last_two_items_of_path_match(&item_path, generic_args, name))
        }

        // A generic argument containing `->` (fn-pointer / `Fn`-sugar rendering) defeats
        // simple bracket counting: the arrow's `>` reads as a close. Extraction must
        // decline (clean no-match), never return a truncated argument list. Note the
        // full pipeline declines such candidates one stage earlier (the top-level `::`
        // split leaves them unmatchable), so the direct assert is what exercises this
        // guard; the end-to-end assert pins the pipeline's own no-match.
        #[test]
        fn impl_self_type_fn_ptr_args_decline() {
            assert_eq!(impl_self_type_generic_args("<impl m::S<fn() -> u32, A>>"), None);
            let name = "method";
            let item_path = format!("m::x::<impl m::S<fn() -> u32, A>>::{name}");
            assert!(!last_two_items_of_path_match(&item_path, "::<fn()->u32,A>", name));
        }

        // An arrow-bearing list corrupts the comma-depth scan (the `>` of `->` closes
        // nothing), which could split at a nested comma and strip parens that aren't
        // top-level. Normalization is skipped wholesale for such lists; unstripped
        // parens can only fail to match, never match the wrong candidate.
        #[test]
        fn strip_redundant_parens_arrow_list_unchanged() {
            let args = "::<fn()->u32,(dyn Any + 'static),B>";
            assert_eq!(strip_redundant_parens(args), args);
        }

        // generic_args_to_string strips whitespace before this helper ever runs, but the
        // helper shouldn't rely on its caller: a spaced turbofish must match on the
        // primary (same-module) path too, as it already does on the fallback path.
        #[test]
        fn whitespace_insensitive_primary_match() {
            assert!(last_two_items_of_path_match("m::S::<u32, A>::f", "::<u32, A>", "f"));
        }

        // def_path_str separates arguments with ", ", so every argument after the first
        // arrives from the top-level split with a leading space. The paren-strip must
        // still recognize a trait-object bound there; the bare spelling matches
        // regardless of the bound's position in the list.
        #[test]
        fn impl_self_type_dyn_second_position() {
            assert_eq!(
                strip_redundant_parens("u32, (dyn core::any::Any + 'static)"),
                "u32,dyn core::any::Any + 'static"
            );
            let name = "method";
            let item_path =
                format!("m::x::<impl m::Q<u32, (dyn core::any::Any + 'static)>>::{name}");
            assert!(last_two_items_of_path_match(
                &item_path,
                "::<u32, dyn core::any::Any + 'static>",
                name
            ));
        }

        // A trait-object argument on an impl BESIDE its type (primary path): def_path_str
        // renders `(dyn ...)`, and generic_args_to_string hands us a whitespace-free user
        // side — so both must normalize equal. Inputs here are whitespace-free, matching
        // what the pipeline actually produces (a spaced input would hide the bug).
        #[test]
        fn dyn_bound_parens_in_module() {
            let name = "double_tag";
            let item_path = format!("ty::D::<(dynstd::any::Any+'static)>::{name}");
            assert!(last_two_items_of_path_match(&item_path, "::<dynstd::any::Any+'static>", name));
            assert!(last_two_items_of_path_match(
                &item_path,
                "::<(dynstd::any::Any+'static)>",
                name
            ));
        }

        // Same, on the cross-module `<impl ...>` fallback path.
        #[test]
        fn dyn_bound_parens_cross_module() {
            let name = "double_tag";
            let item_path = format!("ops::<impl ty::D<(dynstd::any::Any+'static)>>::{name}");
            assert!(last_two_items_of_path_match(&item_path, "::<dynstd::any::Any+'static>", name));
            assert!(last_two_items_of_path_match(
                &item_path,
                "::<(dynstd::any::Any+'static)>",
                name
            ));
        }

        // A tuple argument's parens are semantic: they must NOT be stripped, so a tuple
        // never matches the same types spelled as a flat argument list.
        #[test]
        fn tuple_parens_preserved() {
            let name = "f";
            let item_path = format!("m::S::<(u32,u64),A>::{name}");
            assert!(last_two_items_of_path_match(&item_path, "::<(u32,u64),A>", name));
            assert!(!last_two_items_of_path_match(&item_path, "::<u32,u64,A>", name));
        }

        #[test]
        fn multibyte_path_char_boundary() {
            // A multibyte char before the first `::` used to desync the splitter's
            // byte/char indexing (char-boundary panic on the part slice).
            let generic_args = "::<u32>";
            let name = "unchecked_add";
            let item_path = format!("café::núm::NonZero{generic_args}::{name}");
            assert!(last_two_items_of_path_match(&item_path, generic_args, name))
        }

        #[test]
        fn multibyte_path_component_kept() {
            // Same desync could instead silently drop a path component.
            let generic_args = "::<u32>";
            let name = "unchecked_add";
            let item_path = format!("éa::NonZero{generic_args}::{name}");
            assert!(last_two_items_of_path_match(&item_path, generic_args, name))
        }

        #[test]
        fn multibyte_path_char_const_generic() {
            // The description's realistic trigger: a non-ASCII `char` const-generic
            // puts a multibyte char inside the generic-args part (not a leading
            // component), which desynced the old byte/char guard.
            let generic_args = "::<'🦀'>";
            let name = "f";
            let item_path = format!("m::S{generic_args}::{name}");
            assert!(last_two_items_of_path_match(&item_path, generic_args, name))
        }
    }
}
