// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Logic used for generating the code that replaces a function with its contract.

use proc_macro2::{Ident, Span, TokenStream};
use quote::quote;
use std::mem;
use syn::{Block, Stmt};

use super::{
    ContractConditionsData, ContractConditionsHandler, ContractMode, INTERNAL_RESULT_IDENT,
    helpers::*,
    shared::{build_ensures, split_for_remembers, try_as_result_assign},
};

/// The prefix of the locals in which a replace closure saves its `modifies` targets.
///
/// These locals have mixed-site hygiene (see [`Span::mixed_site`]), so only the code that this
/// macro generates sees them. With call-site hygiene, an argument with the name of a target
/// would resolve to the target saved before it, and the replacement would havoc the wrong
/// place.
const INTERNAL_TARGET_PREFIX: &str = "__kani_modifies_target_";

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

    /// The statement that consumes, at the end of the replace closure, the arguments that the
    /// function body consumes, without dropping them.
    ///
    /// The contract describes what happens to an argument that the function consumes (moves):
    /// the check closure runs the body in the modifies wrapper, which owns such an argument, so
    /// the body drops it, if at all, inside the frame and before the postcondition is checked.
    /// The replacement must not drop it again after it assumes the postcondition. An argument
    /// that the body does not consume is only borrowed by the wrapper, and it is dropped after
    /// the check, as the function drops it when it returns. The replacement must drop it too.
    ///
    /// Which arguments the wrapper owns depends on how the closure captures them, which only
    /// the compiler knows. So the replacement builds a closure with the same body and the same
    /// argument redefinitions as the wrapper, never calls it, and forgets it: it captures (and
    /// so takes out of the replacement) exactly the arguments that the wrapper owns, and
    /// forgetting it suppresses their destructors. The other arguments are dropped as before,
    /// when the replace closure, or the function for an owned receiver, returns. The closure is
    /// never called, so Kani does not generate code for its body.
    fn consume_like_body(&self) -> Stmt {
        let output = &self.annotated_fn.sig.output;
        let redefs_mut_only = self.arg_redefinitions(true);
        let stmts = &self.annotated_fn.block.stmts;
        syn::parse_quote!(
            #[allow(dead_code, unused_variables, unused_mut, unreachable_code)]
            let () = kani::internal::forget_captures(|| #output {
                #redefs_mut_only
                #(#stmts)*
            });
        )
    }

    /// Split an existing replace body of the form
    ///
    /// ```ignore
    /// // multiple preconditions and argument copies like like
    /// kani::assert(.. precondition);
    /// let arg_name = kani::internal::untracked_deref(&arg_value);
    /// // multiple `modifies` targets, evaluated in the entry state
    /// let __kani_modifies_target_0 = unsafe { kani::internal::Pointer::assignable(..) };
    /// // single result havoc
    /// let result : ResultType = kani::any();
    ///
    /// // multiple target havocs
    /// unsafe { kani::internal::write_any(__kani_modifies_target_0) };
    /// // argument redefinitions
    /// let arg = arg;
    /// // multiple postconditions
    /// kani::assume(postcond);
    /// // multiple argument copy (used in postconditions) cleanups
    /// std::mem::forget(arg_name);
    /// // single consumption of the arguments that the body consumes
    /// let () = kani::internal::forget_captures(|| { .. });
    /// // single return
    /// result
    /// ```
    ///
    /// Such that the first vector contains everything up to and including the single result havoc,
    /// the second one the rest, excluding the consumption and the return, and the third value is
    /// the consumption, if any.
    ///
    fn split_replace(&self, mut stmts: Vec<Stmt>) -> (Vec<Stmt>, Vec<Stmt>, Option<Stmt>) {
        // Pop the return result since we always re-add it.
        stmts.pop();
        // Likewise the consumption of the arguments; re-added at the tail.
        let consume = stmts.pop_if(|stmt| is_replace_consumption(stmt));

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
        (before.to_vec(), after.to_vec(), consume)
    }

    /// Create the body of a stub for this contract.
    ///
    /// Wraps the conditions from this attribute around a prior call. If
    /// `use_nondet_result` is `true` we will use `kani::any()` to create a
    /// result, otherwise whatever the `body` of our annotated function was.
    ///
    /// `use_nondet_result` will only be true if this is the first time we are
    /// generating a replace function.
    ///
    /// `consume` is the statement that consumes the arguments that the body consumes (see
    /// [`Self::consume_like_body`]). It stays at the tail, after every use of the arguments
    /// (preconditions, remembers, modifies targets, postconditions). It also takes an owned
    /// receiver that the body consumes out of the annotated function's own scope, which
    /// `const fn`s whose receiver type has a destructor require (E0493): `self` cannot be
    /// re-bound like the other arguments in `arg_redefinitions`.
    fn expand_replace_body(
        &self,
        before: &[Stmt],
        after: &[Stmt],
        consume: Option<&Stmt>,
    ) -> TokenStream {
        let consume = quote!(#consume);
        match &self.condition_type {
            ContractConditionsData::Requires { attr } => {
                let Self { attr_copy, .. } = self;
                let result = Ident::new(INTERNAL_RESULT_IDENT, Span::call_site());
                let assert_bracketed = bracket_clause_stmt(
                    quote!(#attr),
                    quote!(kani::assert(#attr, stringify!(#attr_copy));),
                );
                quote!({
                    #assert_bracketed
                    #(#before)*
                    #(#after)*
                    #consume
                    #result
                })
            }
            ContractConditionsData::PanicsOnlyIf { attr } => {
                // After checking the preconditions, the replacement may panic if the condition
                // holds. The panic is a panic of the caller, checked against the caller's own
                // contract.
                let Self { attr_copy, .. } = self;
                let result = Ident::new(INTERNAL_RESULT_IDENT, Span::call_site());
                let reject_moves = reject_moves(quote!(#attr));
                let cond = bracket_clause_expr(quote!(#attr));
                let fn_name = &self.annotated_fn.sig.ident;
                let (asserts, rest_of_before) = split_for_remembers(before, ContractMode::Replace);
                quote!({
                    #(#asserts)*
                    #reject_moves
                    if #cond && kani::any::<bool>() {
                        kani::panic(concat!(
                            "`", stringify!(#fn_name), "` may panic: `panics_only_if(",
                            stringify!(#attr_copy), ")` held"
                        ));
                    }
                    #(#rest_of_before)*
                    #(#after)*
                    #consume
                    #result
                })
            }
            ContractConditionsData::PanicsIf { attr } => {
                // After checking the preconditions, the replacement panics if the condition holds.
                let Self { attr_copy, .. } = self;
                let result = Ident::new(INTERNAL_RESULT_IDENT, Span::call_site());
                let reject_moves = reject_moves(quote!(#attr));
                let cond = bracket_clause_expr(quote!(#attr));
                let fn_name = &self.annotated_fn.sig.ident;
                let (asserts, rest_of_before) = split_for_remembers(before, ContractMode::Replace);
                quote!({
                    #(#asserts)*
                    #reject_moves
                    if #cond {
                        kani::panic(concat!(
                            "`", stringify!(#fn_name), "` panics: `panics_if(",
                            stringify!(#attr_copy), ")` held"
                        ));
                    }
                    #(#rest_of_before)*
                    #(#after)*
                    #consume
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
                    kani::internal::contract_assume(#ensures_bracketed);
                    #consume
                    #result
                })
            }
            ContractConditionsData::Modifies { attr } => {
                // Evaluate every target in the entry state, before any target is havocked, as
                // the check closure does: a target may depend on another target, such as
                // `&mut cells[*idx as usize]` and `idx`. The targets are saved in locals before
                // the result havoc, which every `modifies` attribute keeps in front of the
                // havocs (see `split_replace`), so this also holds for targets in separate
                // attributes.
                //
                // The havocs go right after the result havoc. On the first expansion, the
                // statements after it are the argument redefinitions of
                // `initial_replace_stmts` (`let t = t;`), which move the arguments into new
                // locals. A target in the storage of an argument passed by value (such as the
                // `Cell` of a token) points into the old local, so it must be havocked before
                // the move copies its value into the new one, which the postconditions read
                // and the replacement drops. On later expansions, `split_replace` puts the
                // redefinitions in `after`, so the havocs of every attribute precede them.
                let result = Ident::new(INTERNAL_RESULT_IDENT, Span::call_site());
                let first = before.iter().filter(|stmt| is_replace_target(stmt)).count();
                let targets: Vec<Ident> = (first..first + attr.len())
                    .map(|i| {
                        Ident::new(&format!("{INTERNAL_TARGET_PREFIX}{i}"), Span::mixed_site())
                    })
                    .collect();
                let target_stmts = attr.iter().zip(&targets).map(|(attr, target)| {
                    let reject_moves =
                        reject_moves(quote!(kani::internal::untracked_deref(&#attr)));
                    let bracketed =
                        bracket_clause_expr(quote!(kani::internal::untracked_deref(&#attr)));
                    quote!(
                        #reject_moves
                        let #target = unsafe { kani::internal::Pointer::assignable(#bracketed) };
                    )
                });
                let havoc_stmts = targets
                    .iter()
                    .map(|target| quote!(unsafe { kani::internal::write_any(#target) };));
                let havoc_pos = before
                    .iter()
                    .position(is_replace_return_havoc)
                    .expect("ICE: Could not find result let binding in statement sequence");
                let (entry, rest) = before.split_at(havoc_pos);
                let (result_havoc, redefs) = rest.split_at(1);
                quote!({
                    #(#entry)*
                    #(#target_stmts)*
                    #(#result_havoc)*
                    #(#havoc_stmts)*
                    #(#redefs)*
                    #(#after)*
                    #consume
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
        let body = self.expand_replace_body(&before, &[], Some(&self.consume_like_body()));

        quote!(
            #[kanitool::is_contract_generated(replace)]
            #[allow(dead_code, unused_variables, unused_mut)]
            let mut #replace_ident = kani_force_fn_once(|| #output #body);
        )
    }

    /// Expand the `replace` body with the new attribute.
    pub fn expand_replace(&self, closure: &mut Stmt) {
        let body = closure_body(closure);
        let (before, after, consume) = self.split_replace(mem::take(&mut body.block.stmts));
        let stream = self.expand_replace_body(&before, &after, consume.as_ref());
        *body = syn::parse2(stream).unwrap();
    }
}

/// Is this the statement `let () = kani::internal::forget_captures(..);` that
/// [`ContractConditionsHandler::consume_like_body`] emits at the tail of a replace body.
///
/// The statement binds no name, so no item in scope can clash with it (a `let` binding can't
/// shadow a static, whatever its hygiene). The user's code only appears inside the closure, so
/// this is the only such statement in a replace body.
fn is_replace_consumption(stmt: &syn::Stmt) -> bool {
    let syn::Stmt::Local(syn::Local {
        pat: syn::Pat::Tuple(syn::PatTuple { elems, .. }),
        init: Some(syn::LocalInit { expr, diverge: None, .. }),
        ..
    }) = stmt
    else {
        return false;
    };
    let syn::Expr::Call(syn::ExprCall { func, .. }) = expr.as_ref() else {
        return false;
    };
    elems.is_empty()
        && matches!(func.as_ref(), syn::Expr::Path(syn::ExprPath { path, .. })
            if path.segments.iter().map(|s| s.ident.to_string()).eq(["kani", "internal", "forget_captures"]))
}

/// Is this the statement `let __kani_modifies_target_<n> = ..;` that saves a `modifies` target
/// (see [`ContractConditionsHandler::expand_replace_body`]).
fn is_replace_target(stmt: &syn::Stmt) -> bool {
    matches!(
        stmt,
        syn::Stmt::Local(syn::Local { pat: syn::Pat::Ident(syn::PatIdent { ident, .. }), .. })
            if ident.to_string().starts_with(INTERNAL_TARGET_PREFIX)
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
