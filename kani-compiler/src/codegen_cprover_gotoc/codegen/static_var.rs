// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! This file contains functions related to codegenning MIR static variables into gotoc

use crate::codegen_cprover_gotoc::GotocCtx;
use crate::kani_middle::{is_interior_mut, readable_name};
use cbmc::goto_program::{Expr, Location, Stmt, Type};
use rustc_public::CrateDef;
use rustc_public::mir::mono::{Instance, StaticDef};
use tracing::debug;

impl GotocCtx<'_, '_> {
    /// Ensures a static variable is initialized.
    ///
    /// Note that each static variable have their own location in memory. Per Rust documentation:
    /// "statics declare global variables. These represent a memory address."
    /// Source: <https://rust-lang.github.io/rfcs/0246-const-vs-static.html>
    pub fn codegen_static(&mut self, def: StaticDef) {
        debug!("codegen_static");
        let alloc = def.eval_initializer().unwrap();
        let symbol_name = Instance::from(def).mangled_name();
        self.codegen_alloc_in_memory(
            alloc,
            symbol_name,
            self.codegen_span_stable(def.span()),
            is_interior_mut(self.tcx, def.ty()),
            false,
        );
    }

    /// Mutates the Goto-C symbol table to add a forward-declaration of the static variable.
    pub fn declare_static(&mut self, def: StaticDef) {
        let instance = Instance::from(def);
        // Unique mangled monomorphized name.
        let symbol_name = instance.mangled_name();
        // Pretty name which may include function name.
        let pretty_name = readable_name(instance);
        debug!(?def, ?symbol_name, ?pretty_name, "declare_static");

        let typ = self.codegen_ty_stable(instance.ty());
        let location = self.codegen_span_stable(def.span());
        // Contracts instrumentation relies on `--nondet-static-exclude` to properly
        // havoc static variables. Kani uses the location and pretty name to identify
        // the correct variables. If the wrong name is used, CBMC may fail silently.
        // More details at https://github.com/diffblue/cbmc/issues/8225.
        self.static_symbols.push(symbol_name.as_str().into());
        self.ensure_global_var(symbol_name, false, typ, location)
            .set_is_hidden(false) // Static items are always user defined.
            .set_pretty_name(pretty_name);
    }

    /// Declare a temporary that holds the addresses of the static items of this codegen unit.
    ///
    /// CBMC gives a pointer-typed nondet the points-to set of the objects that the current
    /// points-to sets mention, and an assumption that later pins the pointer to an object does
    /// not add that object to the set. If the program has not accessed a static before the
    /// nondet, a dereference of the pointer cannot reach the static: a write is lost and a read
    /// returns an arbitrary value. Declaring this temporary just before the nondet adds the
    /// statics to the set. Every static item is declared before any function is codegened.
    pub fn declare_static_addresses(&mut self, loc: Location) -> Option<Stmt> {
        if self.static_symbols.is_empty() {
            return None;
        }
        let addresses: Vec<Expr> = self
            .static_symbols
            .iter()
            .map(|name| {
                let symbol = self.symbol_table.lookup(*name).unwrap();
                symbol.to_expr().address_of().cast_to(Type::void_pointer())
            })
            .collect();
        let typ = Type::void_pointer().array_of(addresses.len());
        let value = Expr::array_expr(typ.clone(), addresses);
        Some(self.decl_temp_variable(typ, Some(value), loc).1)
    }
}
