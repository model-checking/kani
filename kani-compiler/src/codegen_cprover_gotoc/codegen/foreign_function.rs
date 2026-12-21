// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
//! This module implements foreign function handling.
//!
//! Kani currently only support CBMC built-in functions that are declared in the `cprover_bindings`
//! crate, and allocation functions defined in `kani_lib.c`.
//!
//! All other functions will be replaced by an unimplemented check, due to current issues with
//! linking and usability unless unstable C-FFI support is enabled.
use std::collections::HashSet;

use crate::codegen_cprover_gotoc::GotocCtx;
use crate::codegen_cprover_gotoc::codegen::PropertyClass;
use crate::codegen_cprover_gotoc::overrides::CLAUSE_DEPTH_SYMBOL;
use crate::kani_middle::nonnull_pointee;
use crate::unwrap_or_return_codegen_unimplemented_stmt;
use cbmc::goto_program::{Expr, ExprValue, Location, Stmt, Symbol, Type};
use cbmc::{InternString, InternedString};
use lazy_static::lazy_static;
use rustc_public::CrateDef;
use rustc_public::abi::{CallConvention, PassMode};
use rustc_public::mir::Place;
use rustc_public::mir::mono::Instance;
use rustc_public::ty::{RigidTy, Ty, TyKind};
use tracing::{debug, trace};

lazy_static! {
    /// The list of Rust allocation functions that are declared in the `core::alloc` module
    /// but defined by each backend.
    /// For our `goto-program` backend, these functions are defined inside `kani_lib.c`.
    /// For now, we blindly trust that the definitions in `kani_lib.c` are kept in sync with the
    /// declarations from the standard library, provided here:
    /// <https://stdrs.dev/nightly/x86_64-unknown-linux-gnu/alloc/alloc/index.html>
    static ref RUST_ALLOC_FNS: HashSet<InternedString> = {
        HashSet::from([
            "__rust_alloc".into(),
            "__rust_alloc_zeroed".into(),
            "__rust_dealloc".into(),
            "__rust_realloc".into(),
            "__rust_no_alloc_shim_is_unstable_v2".into(),
        ])
    };
}

impl GotocCtx<'_, '_> {
    /// Generate the symbol and symbol table entry for foreign items.
    ///
    /// CBMC built-in functions that are supported by Kani are always added to the symbol table, and
    /// this function will return them.
    ///
    /// For other foreign items, we declare a shim and add to the list of foreign shims to be
    /// handled later.
    pub fn codegen_foreign_fn(&mut self, instance: Instance) -> &Symbol {
        debug!(?instance, "codegen_foreign_function");
        let trimmed_fn_name = instance.trimmed_name().intern();
        let mangled_fn_name = instance.mangled_name().intern();
        let loc = self.codegen_span_stable(instance.def.span());
        if self.symbol_table.contains(mangled_fn_name) {
            // Symbol has been added (a built-in CBMC function)
            self.symbol_table.lookup(mangled_fn_name).unwrap()
        } else if self.symbol_table.contains(trimmed_fn_name) {
            // Symbol has been added (a Rust allocation function)
            self.symbol_table.lookup(trimmed_fn_name).unwrap()
        } else if RUST_ALLOC_FNS.contains(&trimmed_fn_name) {
            // Add a Rust alloc lib function as is declared by core.
            // We use the trimmed name to ensure that it matches the function names in kani_lib.c
            self.ensure(trimmed_fn_name, |gcx, _| {
                let typ = gcx.codegen_ffi_type(instance);
                Symbol::function(trimmed_fn_name, typ, None, instance.name(), loc)
                    .with_is_extern(true)
            })
        } else if self.is_cffi_enabled()
            && !self.is_unsupported_variadic(instance)
            && instance.fn_abi().unwrap().conv == CallConvention::C
        {
            // When C-FFI feature is enabled, we just trust the rust declaration.
            // TODO: Add proper casting and clashing definitions check.
            // https://github.com/model-checking/kani/issues/2426
            self.ensure(mangled_fn_name, |gcx, _| {
                let typ = gcx.codegen_ffi_type(instance);
                Symbol::function(mangled_fn_name, typ, None, instance.name(), loc)
                    .with_is_extern(true)
            })
        } else {
            let shim_name = format!("{mangled_fn_name}_ffi_shim");
            trace!(?shim_name, "codegen_foreign_function");
            self.ensure(&shim_name, |gcx, _| {
                // Generate a shim with an unsupported C-FFI error message.
                let typ = gcx.codegen_ffi_type(instance);
                Symbol::function(
                    &shim_name,
                    typ,
                    Some(gcx.codegen_ffi_shim(shim_name.as_str().into(), instance)),
                    instance.name(),
                    loc,
                )
            })
        }
    }

    /// The address of the foreign function `instance`, taken to call it through a function
    /// pointer (a `ReifyFnPointer` cast, or a function pointer in a constant).
    ///
    /// In a harness that evaluates contract clauses, this is the address of a wrapper that fails
    /// if a clause evaluation calls it, and then calls the function. The clause effect check
    /// forbids a direct call of a foreign function in a clause, since it cannot see the effects
    /// of its code (a C function, a CBMC built-in, a function of `kani_lib.c`). A call through a
    /// pointer, which may have the Rust ABI, is indirect: the wrapper catches it, whatever the
    /// ABI and whichever harness creates the pointer. Direct calls do not go through it.
    pub fn codegen_foreign_fn_pointer(&mut self, instance: Instance, loc: Location) -> Expr {
        let target = self.codegen_func_expr(instance, loc);
        let depth = self.symbol_table.lookup(CLAUSE_DEPTH_SYMBOL).map(|depth| depth.to_expr());
        let (Some(depth), ExprValue::Symbol { identifier }, Type::Code { parameters, return_type }) =
            (depth, target.value(), target.typ())
        else {
            // The harness evaluates no clause, or the function is variadic, which Kani does not
            // support.
            return target.address_of();
        };
        let wrapper_name: InternedString = format!("{identifier}::kani_clause_pointer").intern();
        if !self.symbol_table.contains(wrapper_name) {
            let (parameters, return_type) = (parameters.clone(), (**return_type).clone());
            let params: Vec<_> = parameters
                .iter()
                .enumerate()
                .map(|(idx, param)| {
                    let name = format!("{wrapper_name}::param_{idx}");
                    let base_name = format!("param_{idx}");
                    let typ = param.typ().clone();
                    let sym = Symbol::variable(&name, &base_name, typ.clone(), loc)
                        .with_is_parameter(true);
                    let arg = sym.to_expr();
                    self.symbol_table.insert(sym);
                    (typ.as_parameter(Some(name.into()), Some(base_name.into())), arg)
                })
                .collect();
            let zero = Expr::int_constant(0, depth.typ().clone());
            let check = self.codegen_assert(
                depth.eq(zero),
                PropertyClass::ContractClause,
                &format!(
                    "contract clause calls the foreign function `{}` through a function pointer",
                    instance.trimmed_name()
                ),
                loc,
            );
            let call = target.call(params.iter().map(|(_, arg)| arg.clone()).collect());
            let ret = if return_type.is_empty() {
                Stmt::block(vec![call.as_stmt(loc), Stmt::ret(None, loc)], loc)
            } else {
                Stmt::ret(Some(call), loc)
            };
            let typ = Type::code(params.into_iter().map(|(param, _)| param).collect(), return_type);
            let body = Stmt::block(vec![check, ret], loc);
            self.symbol_table.insert(Symbol::function(
                wrapper_name,
                typ,
                Some(body),
                format!("{}::kani_clause_pointer", instance.name()),
                loc,
            ));
        }
        self.symbol_table.lookup(wrapper_name).unwrap().to_expr().address_of()
    }

    /// Generate a function call to a foreign function by potentially casting arguments and return value, since
    /// the external function definition may not match exactly its Rust declaration.
    /// See <https://github.com/model-checking/kani/issues/1350#issuecomment-1192036619> for more details.
    pub fn codegen_foreign_call(
        &mut self,
        fn_expr: Expr,
        args: Vec<Expr>,
        ret_place: &Place,
        loc: Location,
    ) -> Stmt {
        let expected_args = fn_expr
            .typ()
            .parameters()
            .unwrap()
            .iter()
            .zip(args)
            .map(|(param, arg)| {
                let param_typ = param.typ().clone();
                // `cast_to` only handles scalar conversions. When an aggregate is
                // involved — e.g. `core::ptr::Alignment` (a struct) passed where the C
                // shim in `kani_lib.c` declares `size_t` — reinterpret the bits with
                // `transmute_to` instead (the two are ABI-identical).
                if arg.typ().is_scalar() && param_typ.is_scalar() {
                    arg.cast_to(param_typ)
                } else if *arg.typ() == param_typ {
                    arg
                } else {
                    arg.transmute_to(param_typ, &self.symbol_table)
                }
            })
            .collect::<Vec<_>>();
        let call_expr = fn_expr.call(expected_args);

        let ret_kind = self.place_ty_stable(ret_place).kind();
        if ret_kind.is_unit() || matches!(ret_kind, TyKind::RigidTy(RigidTy::Never)) {
            call_expr.as_stmt(loc)
        } else {
            let ret_expr = unwrap_or_return_codegen_unimplemented_stmt!(
                self,
                self.codegen_place_stable(ret_place, loc)
            )
            .goto_expr;
            let ret_type = ret_expr.typ().clone();
            ret_expr.assign(call_expr.cast_to(ret_type), loc)
        }
    }

    /// Checks whether C-FFI has been enabled or not.
    /// When enabled, we blindly encode the function type as is.
    fn is_cffi_enabled(&self) -> bool {
        self.queries.args().unstable_features.iter().any(|arg| arg == "c-ffi")
    }

    /// Generate code for a foreign function shim.
    fn codegen_ffi_shim(&mut self, shim_name: InternedString, instance: Instance) -> Stmt {
        debug!(?shim_name, ?instance, sym=?self.symbol_table.lookup(shim_name), "generate_foreign_shim");

        let loc = self.codegen_span_stable(instance.def.span());
        let unsupported_check = self.codegen_ffi_unsupported(instance, loc);
        Stmt::block(vec![unsupported_check], loc)
    }

    /// Generate type for the given foreign instance.
    fn codegen_ffi_type(&mut self, instance: Instance) -> Type {
        let fn_name = instance.mangled_name();
        let loc = self.codegen_span_stable(instance.def.span());
        if self.is_unsupported_variadic(instance) {
            // See `is_unsupported_variadic`: the ABI is unavailable, so take the parameter types
            // from the signature. The shim still gets the unsupported-construct body every FFI
            // shim gets, and CBMC requires a body's parameters to be named symbols.
            let sig = instance.ty().kind().fn_sig().unwrap().value;
            let params = sig
                .inputs()
                .iter()
                .enumerate()
                .map(|(idx, ty)| {
                    let arg_name = format!("{fn_name}::param_{idx}");
                    let base_name = format!("param_{idx}");
                    let arg_type = self.codegen_ty_stable(*ty);
                    let sym = Symbol::variable(&arg_name, &base_name, arg_type.clone(), loc)
                        .with_is_parameter(true);
                    self.symbol_table.insert(sym);
                    arg_type.as_parameter(Some(arg_name.into()), Some(base_name.into()))
                })
                .collect();
            let ret_type = self.codegen_ffi_ret_type(sig.output());
            return Type::variadic_code(params, ret_type);
        }
        let fn_abi = instance.fn_abi().unwrap();
        let params = fn_abi
            .args
            .iter()
            .enumerate()
            .filter(|&(_, arg)| arg.mode != PassMode::Ignore)
            .map(|(idx, arg)| {
                let arg_name = format!("{fn_name}::param_{idx}");
                let base_name = format!("param_{idx}");
                // `core::mem::Alignment` is `repr(transparent)` over a `repr(usize)`
                // enum (ABI-identical to `usize`). As of nightly-2026-02-16 the Rust
                // allocation shims (`__rust_alloc` etc.) take their alignment argument
                // as `Alignment` rather than `usize`. Its goto type is not `size_t`,
                // which would mismatch the `size_t` parameters of the C definitions in
                // `kani_lib.c` at link time, leaving the allocator body unlinked (so it
                // havocs and may "fail", making the OOM path reachable). Represent it as
                // `size_t` for FFI so the definitions link.
                let arg_type = if is_alignment(arg.ty) {
                    Type::size_t()
                } else if let Some(pointee) = nonnull_pointee(arg.ty) {
                    self.codegen_ty_stable(pointee).to_pointer()
                } else {
                    self.codegen_ty_stable(arg.ty)
                };
                let sym = Symbol::variable(&arg_name, &base_name, arg_type.clone(), loc)
                    .with_is_parameter(true);
                self.symbol_table.insert(sym);
                arg_type.as_parameter(Some(arg_name.into()), Some(base_name.into()))
            })
            .collect();
        let ret_type = self.codegen_ffi_ret_type(fn_abi.ret.ty);

        if fn_abi.c_variadic {
            Type::variadic_code(params, ret_type)
        } else {
            Type::code(params, ret_type)
        }
    }

    /// Generate the return type of a foreign function.
    ///
    /// A C function returning `void` is declared in Rust as returning `()`, or `!` if it does
    /// not return. Declare it as returning `void`, not `struct Unit` (or `struct Never`), so that
    /// it links with its C definition. [`Self::codegen_foreign_call`] does not assign the result
    /// of such a call.
    fn codegen_ffi_ret_type(&mut self, ret_ty: Ty) -> Type {
        let ret_kind = ret_ty.kind();
        if ret_kind.is_unit() || matches!(ret_kind, TyKind::RigidTy(RigidTy::Never)) {
            Type::empty()
        } else {
            self.codegen_ty_stable(ret_ty)
        }
    }

    /// Kani does not currently support FFI functions except for built-in CBMC functions.
    ///
    /// This will behave like `codegen_unimplemented_stmt` but print a message that includes
    /// the name of the function not supported and the calling convention.
    fn codegen_ffi_unsupported(&mut self, instance: Instance, loc: Location) -> Stmt {
        let fn_name = &instance.mangled_name();
        debug!(?fn_name, ?loc, "codegen_ffi_unsupported");

        // Save this occurrence so we can emit a warning in the compilation report.
        let entry = self.unsupported_constructs.entry("foreign function".into()).or_default();
        entry.push(loc);

        // Asking for the ABI of a non-C variadic aborts the compilation (c.f.
        // `is_unsupported_variadic`), so name the convention from the declaration for those.
        let (call_conv, url) = if self.is_unsupported_variadic(instance) {
            (
                format!("{:?}", instance.ty().kind().fn_sig().unwrap().value.abi),
                "https://github.com/model-checking/kani/issues/4817",
            )
        } else {
            let conv = instance.fn_abi().unwrap().conv;
            let url = if conv == CallConvention::C {
                "https://github.com/model-checking/kani/issues/2423"
            } else {
                "https://github.com/model-checking/kani/issues/new/choose"
            };
            (format!("{conv:?}"), url)
        };
        let msg = format!("call to foreign \"{call_conv}\" function `{fn_name}`");
        self.codegen_assert_assume(
            Expr::bool_false(),
            PropertyClass::UnsupportedConstruct,
            &GotocCtx::unsupported_msg(&msg, Some(url)),
            loc,
        )
    }
}

/// Returns `true` if `ty` is the standard library's `Alignment`, under either the `core` or `std`
/// path and under either the `mem` module (as of nightly-2026-03-21) or the `ptr` module (before).
///
/// That type is `repr(transparent)` over a `repr(usize)` enum and is therefore
/// ABI-identical to `usize`, but its goto type is not `size_t`. We treat it as
/// `size_t` in foreign (FFI) signatures so that Rust's allocation shims match the
/// `size_t`-typed definitions in `kani_lib.c`.
fn is_alignment(ty: rustc_public::ty::Ty) -> bool {
    matches!(
        ty.kind(),
        TyKind::RigidTy(RigidTy::Adt(def, _))
            if matches!(
                def.name().as_str(),
                // The type moved from `ptr` to `mem` in nightly-2026-03-21; both paths are matched
                // so that this keeps working across the move.
                "core::mem::Alignment"
                    | "std::mem::Alignment"
                    | "core::ptr::Alignment"
                    | "std::ptr::Alignment"
            )
    )
}
