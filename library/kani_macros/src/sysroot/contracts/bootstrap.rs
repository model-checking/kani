// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Special way we handle the first time we encounter a contract attribute on a
//! function.

use proc_macro2::{Ident, Span};
use quote::quote;
use syn::ImplItemFn;

use super::{ContractConditionsHandler, helpers::*};

impl<'a> ContractConditionsHandler<'a> {
    /// Generate initial contract.
    ///
    /// Generate the function body that dispatches to the check, replace and assert closures, or
    /// to the original body, according to the contract mode that Kani picks.
    pub fn handle_untouched(&mut self) {
        let replace_name = &self.replace_name;
        let modifies_name = &self.modify_name;
        let check_name = &self.check_name;
        let assert_name = &self.assert_name;

        let replace_closure = self.replace_closure();
        let check_closure = self.check_closure();
        let assert_closure = self.assert_closure();

        let span = Span::call_site();
        let replace_ident = Ident::new(&self.replace_name, span);
        let check_ident = Ident::new(&self.check_name, span);
        let assert_ident = Ident::new(&self.assert_name, span);

        // The order of `attrs` and `kanitool::{checked_with,
        // is_contract_generated}` is important here, because macros are
        // expanded outside in. This way other contract annotations in `attrs`
        // sees those attributes and can use them to determine
        // `function_state`.
        let ImplItemFn { attrs, vis, defaultness, sig, block } = self.annotated_fn;
        self.output.extend(quote!(
            #(#attrs)*
            #[kanitool::checked_with = #check_name]
            #[kanitool::replaced_with = #replace_name]
            #[kanitool::asserted_with = #assert_name]
            #[kanitool::modifies_wrapper = #modifies_name]
            #vis #defaultness #sig {
                // Dummy functions used to force the compiler to annotate Kani's
                // closures as `FnOnce`. Without this, Rust infers the generated closures as `FnMut`,
                // preventing us from writing contracts for functions returning mutable references.
                // See https://github.com/model-checking/kani/issues/3764
                #[inline(never)]
                #[kanitool::fn_marker = "kani_force_fn_once"]
                const fn kani_force_fn_once<T, F: FnOnce() -> T>(f: F) -> F {
                    f
                }
                #[inline(never)]
                #[kanitool::fn_marker = "kani_force_fn_once_with_args"]
                const fn kani_force_fn_once_with_args<A, T, F: FnOnce(A) -> T>(f: F) -> F {
                    f
                }
                // Dummy function used to force the compiler to capture the environment.
                // We cannot call closures inside constant functions.
                // This function gets replaced by `kani::internal::call_closure`.
                #[inline(never)]
                #[kanitool::fn_marker = "kani_register_contract"]
                const fn kani_register_contract<T, F: FnOnce() -> T>(f: F) -> T {
                    unreachable!()
                }
                // Dummy function that we replace to pick the contract mode.
                // By default, return ORIGINAL.
                //
                // `#[inline]`, unlike the other markers: this is the only non-generic one, so its
                // single instantiation lives in the defining crate, and `compiler_builtins` cannot
                // call through an upstream monomorphization (rust-lang/rust#137222). `#[inline]`
                // makes rustc emit a local copy in each crate that needs it. Kani still finds the
                // call in MIR because the MIR `Inline` pass is off at Kani's default opt level.
                #[inline]
                #[kanitool::fn_marker = "kani_contract_mode"]
                const fn kani_contract_mode() -> kani::internal::Mode {
                    kani::internal::ORIGINAL
                }
                let kani_contract_mode = kani_contract_mode();
                match kani_contract_mode {
                    kani::internal::REPLACE => {
                        #replace_closure;
                        kani_register_contract(#replace_ident)
                    }
                    kani::internal::SIMPLE_CHECK => {
                        #check_closure;
                        kani_register_contract(#check_ident)
                    }
                    kani::internal::ASSERT => {
                        #assert_closure;
                        kani_register_contract(#assert_ident)
                    }
                    _ => #block
                }
            }
        ));
    }

    /// Handle subsequent contract attributes.
    ///
    /// Find the closures added by the initial setup, parse them and expand their body according
    /// to the attribute being handled.
    pub fn handle_expanded(&mut self) {
        let mut annotated_fn = self.annotated_fn.clone();
        let ImplItemFn { block, .. } = &mut annotated_fn;
        let replace_closure = expect_closure_in_match(&mut block.stmts, "replace");
        self.expand_replace(replace_closure);

        let check_closure = expect_closure_in_match(&mut block.stmts, "check");
        self.expand_check(check_closure);

        let assert_closure = expect_closure_in_match(&mut block.stmts, "assert");
        self.expand_assert(assert_closure);

        self.output.extend(quote!(#annotated_fn));
    }
}
