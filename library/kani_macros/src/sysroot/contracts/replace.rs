// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Logic used for generating the code that replaces a function with its contract.

use proc_macro2::{Ident, Span, TokenStream};
use quote::quote;
use std::mem;
use syn::{Block, Stmt};

use super::{
    ContractConditionsData, ContractConditionsHandler, ContractMode, INTERNAL_RESULT_IDENT,
    INTERNAL_SELF_IDENT,
    helpers::*,
    shared::{build_ensures, split_for_remembers, try_as_result_assign},
};
use crate::sysroot::clause_exits::{ClauseKind, clause_region_expr};
use syn::spanned::Spanned;

impl<'a> ContractConditionsHandler<'a> {
    /// Create initial set of replace statements which is the return havoc.
    fn initial_replace_stmts(&self) -> Vec<syn::Stmt> {
        let return_type = return_type_to_type(&self.annotated_fn.sig.output);
        let result = Ident::new(INTERNAL_RESULT_IDENT, Span::call_site());
        // Add dummy assignments of the input variables to local variables
        // to avoid may drop checks in const generic functions.
        // https://github.com/model-checking/kani/issues/3667
        let redefs = self.arg_redefinitions(false);
        let redefs_block: Block = syn::parse_quote!({#redefs});
        [
            vec![syn::parse_quote!(
                let #result : #return_type = kani::any_modifies();
            )],
            redefs_block.stmts,
        ]
        .concat()
    }

    /// Split an existing replace body of the form
    ///
    /// ```ignore
    /// // multiple preconditions and argument copies like like
    /// kani::assert(.. precondition);
    /// let arg_name = kani::internal::untracked_deref(&arg_value);
    /// // single result havoc
    /// let result : ResultType = kani::any();
    ///
    /// // multiple argument havockings
    /// *unsafe { kani::internal::Pointer::assignable(argument) } = kani::any();
    /// // multiple postconditions
    /// kani::assume(postcond);
    /// // multiple argument copy (used in postconditions) cleanups
    /// std::mem::forget(arg_name);
    /// // single return
    /// result
    /// ```
    ///
    /// Such that the first vector contains everything up to and including the single result havoc
    /// and the second one the rest, excluding the return.
    ///
    fn split_replace(&self, mut stmts: Vec<Stmt>) -> (Vec<Stmt>, Vec<Stmt>) {
        // Pop the return result since we always re-add it.
        stmts.pop();
        // Likewise the owned-receiver move (when present); re-added at the tail.
        if stmts.last().is_some_and(is_replace_receiver_move) {
            stmts.pop();
        }

        let idx = stmts
            .iter()
            .enumerate()
            .find_map(|(i, elem)| is_replace_return_havoc(elem).then_some(i))
            .unwrap_or_else(|| {
                panic!("ICE: Could not find result let binding in statement sequence")
            });
        // We want the result assign statement to end up as the last statement in the first
        // vector, hence the `+1`.
        let (before, after) = stmts.split_at_mut(idx + 1);
        (before.to_vec(), after.to_vec())
    }

    /// Create the body of a stub for this contract.
    ///
    /// Wraps the conditions from this attribute around a prior call. If
    /// `use_nondet_result` is `true` we will use `kani::any()` to create a
    /// result, otherwise whatever the `body` of our annotated function was.
    ///
    /// `use_nondet_result` will only be true if this is the first time we are
    /// generating a replace function.
    fn expand_replace_body(&self, before: &[Stmt], after: &[Stmt]) -> TokenStream {
        // `self` cannot be re-bound like the arguments in `arg_redefinitions`
        // (it is a keyword), so the replace closure would only borrow an owned
        // receiver, leaving the annotated function's own scope to drop it, which
        // `const fn`s whose receiver type has a destructor reject (E0493). Move
        // it into the closure at the tail of the body, after every borrow of
        // `self` (preconditions, remembers, modifies havocs, postconditions), so
        // any drop lands outside const-checking.
        let recv_move = self.has_owned_receiver().then(|| {
            let self_repl = Ident::new(INTERNAL_SELF_IDENT, Span::call_site());
            quote!(let #self_repl = self;)
        });
        match &self.condition_type {
            ContractConditionsData::Requires { attr } => {
                let Self { attr_copy, .. } = self;
                let result = Ident::new(INTERNAL_RESULT_IDENT, Span::call_site());
                let wrapped = in_own_closure(attr);
                let assert_bracketed =
                    bracket_clause_stmt(quote!(kani::assert(#wrapped, stringify!(#attr_copy));));
                quote!({
                    #assert_bracketed
                    #(#before)*
                    #(#after)*
                    #recv_move
                    #result
                })
            }
            ContractConditionsData::PanicsOnlyIf { attr } => {
                // After checking the preconditions, the replacement may panic if the condition
                // holds. The panic is a panic of the caller, checked against the caller's own
                // contract.
                let Self { attr_copy, .. } = self;
                let result = Ident::new(INTERNAL_RESULT_IDENT, Span::call_site());
                let cond = bracket_clause_expr(in_own_closure(attr));
                let fn_name = &self.annotated_fn.sig.ident;
                let (asserts, rest_of_before) = split_for_remembers(before, ContractMode::Replace);
                quote!({
                    #(#asserts)*
                    if #cond && kani::any::<bool>() {
                        kani::panic(concat!(
                            "`", stringify!(#fn_name), "` may panic: `panics_only_if(",
                            stringify!(#attr_copy), ")` held"
                        ));
                    }
                    #(#rest_of_before)*
                    #(#after)*
                    #recv_move
                    #result
                })
            }
            ContractConditionsData::PanicsIf { attr } => {
                // After checking the preconditions, the replacement panics if the condition holds.
                let Self { attr_copy, .. } = self;
                let result = Ident::new(INTERNAL_RESULT_IDENT, Span::call_site());
                let cond = bracket_clause_expr(in_own_closure(attr));
                let fn_name = &self.annotated_fn.sig.ident;
                let (asserts, rest_of_before) = split_for_remembers(before, ContractMode::Replace);
                quote!({
                    #(#asserts)*
                    if #cond {
                        kani::panic(concat!(
                            "`", stringify!(#fn_name), "` panics: `panics_if(",
                            stringify!(#attr_copy), ")` held"
                        ));
                    }
                    #(#rest_of_before)*
                    #(#after)*
                    #recv_move
                    #result
                })
            }
            ContractConditionsData::Ensures { attr } => {
                let (remembers, ensures_clause) = build_ensures(attr);
                let ensures_bracketed = bracket_clause_expr(quote!(#ensures_clause));
                let result = Ident::new(INTERNAL_RESULT_IDENT, Span::call_site());

                let (asserts, rest_of_before) = split_for_remembers(before, ContractMode::Replace);

                quote!({
                    #(#asserts)*
                    #remembers
                    #(#rest_of_before)*
                    #(#after)*
                    kani::assume(#ensures_bracketed);
                    #recv_move
                    #result
                })
            }
            ContractConditionsData::Modifies { attr } => {
                let result = Ident::new(INTERNAL_RESULT_IDENT, Span::call_site());
                let havoc_stmts: Vec<_> = attr
                    .iter()
                    .map(|attr| {
                        // The target is evaluated in this closure, so it is in a region.
                        let target = clause_region_expr(
                            ClauseKind::Modifies,
                            attr.span(),
                            quote!(kani::internal::untracked_deref(&#attr)),
                        );
                        let bracketed = bracket_clause_expr(target);
                        quote!(unsafe {
                            kani::internal::write_any(kani::internal::Pointer::assignable(
                                #bracketed,
                            ))
                        };)
                    })
                    .collect();
                quote!({
                    #(#before)*
                    #(#havoc_stmts)*
                    #(#after)*
                    #recv_move
                    #result
                })
            }
        }
    }

    /// Emit the replace function into the output stream.
    ///
    /// See [`Self::expand_replace_body`] for the most interesting parts of this
    /// function.
    pub fn replace_closure(&self) -> TokenStream {
        let replace_ident = Ident::new(&self.replace_name, Span::call_site());
        let sig = &self.annotated_fn.sig;
        let output = &sig.output;
        let before = self.initial_replace_stmts();
        let body = self.expand_replace_body(&before, &[]);

        quote!(
            #[kanitool::is_contract_generated(replace)]
            #[allow(dead_code, unused_variables, unused_mut)]
            let mut #replace_ident = kani_force_fn_once(|| #output #body);
        )
    }

    /// Expand the `replace` body with the new attribute.
    pub fn expand_replace(&self, closure: &mut Stmt) {
        let body = closure_body(closure);
        let (before, after) = self.split_replace(mem::take(&mut body.block.stmts));
        let stream = self.expand_replace_body(&before, &after);
        *body = syn::parse2(stream).unwrap();
    }
}

/// Is this the owned-receiver move statement (`let self_kani_internal = self;`)
/// that [`ContractConditionsHandler::expand_replace_body`] emits at the tail of a
/// replace body so the receiver drops inside the closure (see that method).
fn is_replace_receiver_move(stmt: &syn::Stmt) -> bool {
    let syn::Stmt::Local(syn::Local {
        pat: syn::Pat::Ident(syn::PatIdent { ident, .. }),
        init: Some(syn::LocalInit { expr, diverge: None, .. }),
        ..
    }) = stmt
    else {
        return false;
    };
    // Match the exact statement `expand_replace_body` emits: a bind of
    // `self_kani_internal` to the bare receiver `self`, and nothing else.
    ident == INTERNAL_SELF_IDENT
        && matches!(
            expr.as_ref(),
            syn::Expr::Path(p)
                if p.qself.is_none()
                    && p.path.segments.len() == 1
                    && p.path.segments[0].ident == "self"
        )
}

/// Is this statement `let result_kani_internal : <...> = kani::any_modifies();`.
fn is_replace_return_havoc(stmt: &syn::Stmt) -> bool {
    let Some(syn::LocalInit { diverge: None, expr: e, .. }) = try_as_result_assign(stmt) else {
        return false;
    };

    matches!(
        e.as_ref(),
        syn::Expr::Call(syn::ExprCall {
            func,
            args,
            ..
        })
        if args.is_empty()
        && matches!(
            func.as_ref(),
            syn::Expr::Path(syn::ExprPath {
                qself: None,
                path,
                attrs,
            })
            if path.segments.len() == 2
            && path.segments[0].ident == "kani"
            && path.segments[1].ident == "any_modifies"
            && attrs.is_empty()
        )
    )
}
