// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Functions that operate third party data structures with no logic that is
//! specific to Kani and contracts.

use proc_macro2::{Ident, Span};
use std::borrow::Cow;
use syn::spanned::Spanned;
use syn::{Attribute, Expr, ExprBlock, Local, LocalInit, PatIdent, Stmt, parse_quote};

/// If an explicit return type was provided it is returned, otherwise `()`.
pub fn return_type_to_type(return_type: &syn::ReturnType) -> Cow<'_, syn::Type> {
    match return_type {
        syn::ReturnType::Default => Cow::Owned(syn::Type::Tuple(syn::TypeTuple {
            paren_token: syn::token::Paren::default(),
            elems: Default::default(),
        })),
        syn::ReturnType::Type(_, typ) => Cow::Borrowed(typ.as_ref()),
    }
}

#[derive(Copy, Clone, Eq, PartialEq)]
pub enum MutBinding {
    Mut,
    NotMut,
}

/// Extract all local bindings from a given pattern.
///
/// Does not support range patterns, or verbatim.
pub fn pat_to_bindings(pat: &syn::Pat) -> Vec<(MutBinding, &Ident)> {
    use syn::Pat;
    let mk_err = |typ| {
        pat.span()
            .unwrap()
            .error(format!("`{typ}` patterns are not supported for functions with contracts"))
            .emit();
        unreachable!()
    };
    match pat {
        Pat::Const(_) => vec![],
        Pat::Ident(PatIdent { ident, subpat: Some(subpat), mutability, .. }) => {
            let mut idents = pat_to_bindings(subpat.1.as_ref());
            idents.push((mutability.map_or(MutBinding::NotMut, |_| MutBinding::Mut), ident));
            idents
        }
        Pat::Ident(PatIdent { ident, mutability, .. }) => {
            vec![(mutability.map_or(MutBinding::NotMut, |_| MutBinding::Mut), ident)]
        }
        Pat::Lit(_) => vec![],
        Pat::Reference(_) => vec![],
        Pat::Tuple(tup) => tup.elems.iter().flat_map(pat_to_bindings).collect(),
        Pat::Slice(slice) => slice.elems.iter().flat_map(pat_to_bindings).collect(),
        Pat::Path(_) => {
            vec![]
        }
        Pat::Or(pat_or) => {
            // Note: Patterns are not accepted in function arguments.
            // No matter what, the same bindings must exist in all the patterns.
            pat_or.cases.first().map(pat_to_bindings).unwrap_or_default()
        }
        Pat::Rest(_) => vec![],
        Pat::Wild(_) => vec![],
        Pat::Paren(inner) => pat_to_bindings(&inner.pat),
        Pat::Range(_) => vec![],
        Pat::Struct(strct) => {
            strct.fields.iter().flat_map(|field_pat| pat_to_bindings(&field_pat.pat)).collect()
        }
        Pat::Verbatim(_) => mk_err("verbatim"),
        Pat::Type(pt) => pat_to_bindings(pt.pat.as_ref()),
        Pat::TupleStruct(tup) => tup.elems.iter().flat_map(pat_to_bindings).collect(),
        _ => mk_err("unknown"),
    }
}

/// Find a closure statement attached with `kanitool::is_contract_generated` attribute.
pub fn find_contract_closure<'a>(
    stmts: &'a mut [Stmt],
    name: &'static str,
) -> Option<&'a mut Stmt> {
    stmts.iter_mut().find(|stmt| {
        if let Stmt::Local(local) = stmt {
            let ident = Ident::new(name, Span::call_site());
            let attr: Attribute = parse_quote!(#[kanitool::is_contract_generated(#ident)]);
            local.attrs.contains(&attr)
        } else {
            false
        }
    })
}

/// Find a closure inside a match block.
///
/// Panic if no closure was found.
pub fn expect_closure_in_match<'a>(stmts: &'a mut [Stmt], name: &'static str) -> &'a mut Stmt {
    let closure = stmts.iter_mut().find_map(|stmt| {
        if let Stmt::Expr(Expr::Match(match_expr), ..) = stmt {
            match_expr.arms.iter_mut().find_map(|arm| {
                let Expr::Block(block) = arm.body.as_mut() else { return None };
                find_contract_closure(&mut block.block.stmts, name)
            })
        } else {
            None
        }
    });
    closure.unwrap_or_else(|| {
        panic!("Internal Failure: Expected to find `{name}` closure, but found none")
    })
}

/// Extract the body of a closure declaration.
pub fn closure_body(closure: &mut Stmt) -> &mut ExprBlock {
    let Stmt::Local(Local { init: Some(LocalInit { expr, .. }), .. }) = closure else {
        unreachable!()
    };
    match expr.as_mut() {
        // The case of closures wrapped in `kani_force_fn_once`
        Expr::Call(call) if call.args.len() == 1 => {
            let arg = call.args.first_mut().unwrap();
            match arg {
                Expr::Closure(closure) => {
                    let Expr::Block(body) = closure.body.as_mut() else { unreachable!() };
                    body
                }
                _ => unreachable!(),
            }
        }

        Expr::Closure(closure) => {
            let Expr::Block(body) = closure.body.as_mut() else { unreachable!() };
            body
        }
        _ => unreachable!(),
    }
}

/// Does the provided path have the same chain of identifiers as `mtch` (match)
/// and no arguments anywhere?
///
/// So for instance (using some pseudo-syntax for the [`syn::Path`]s)
/// `matches_path(std::vec::Vec, &["std", "vec", "Vec"]) == true` but
/// `matches_path(std::Vec::<bool>::contains, &["std", "Vec", "contains"]) !=
/// true`.
///
/// This is intended to be used to match the internal `kanitool` family of
/// attributes which we know to have a regular structure and no arguments.
pub fn matches_path<E>(path: &syn::Path, mtch: &[E]) -> bool
where
    Ident: std::cmp::PartialEq<E>,
{
    path.segments.len() == mtch.len()
        && path.segments.iter().all(|s| s.arguments.is_empty())
        && path.leading_colon.is_none()
        && path.segments.iter().zip(mtch).all(|(actual, expected)| actual.ident == *expected)
}

pub fn is_token_stream_2_comma(t: &proc_macro2::TokenTree) -> bool {
    matches!(t, proc_macro2::TokenTree::Punct(p) if p.as_char() == ',')
}

pub fn chunks_by<'a, T, C: Default + Extend<T>>(
    i: impl IntoIterator<Item = T> + 'a,
    mut pred: impl FnMut(&T) -> bool + 'a,
) -> impl Iterator<Item = C> + 'a {
    let mut iter = i.into_iter();
    std::iter::from_fn(move || {
        let mut new = C::default();
        let mut empty = true;
        for tok in iter.by_ref() {
            empty = false;
            if pred(&tok) {
                break;
            } else {
                new.extend([tok])
            }
        }
        (!empty).then_some(new)
    })
}

macro_rules! assert_spanned_err {
    ($condition:expr, $span_source:expr, $msg:expr, $($args:expr),+) => {
        if !$condition {
            $span_source.span().unwrap().error(format!($msg, $($args),*)).emit();
            assert!(false);
        }
    };
    ($condition:expr, $span_source:expr, $msg:expr $(,)?) => {
        if !$condition {
            $span_source.span().unwrap().error($msg).emit();
            assert!(false);
        }
    };
    ($condition:expr, $span_source:expr) => {
        assert_spanned_err!($condition, $span_source, concat!("Failed assertion ", stringify!($condition)))
    };
}

/// A statement that type-checks `expr` as the body of an `FnMut` closure, in a branch that never
/// runs, so that the borrow checker rejects a move out of a captured variable (such as `self`),
/// which would suppress the variable's destructor when the contract runs as a replacement.
///
/// `FnMut` rather than `Fn` is used so that clauses may still mutably borrow `&mut` parameters
/// (e.g. `modifies` targets like `slice.as_mut_ptr()` or preconditions calling `&mut self`
/// helpers), while moving a captured value still fails with E0507.
pub fn reject_moves(expr: proc_macro2::TokenStream) -> proc_macro2::TokenStream {
    quote::quote!(
        if false {
            let _: &mut dyn FnMut() = &mut || {
                let _ = #expr;
            };
        }
    )
}

/// Wrap the evaluation of a contract clause expression so that the
/// kani_core clause-depth counter is incremented around it and its value is
/// returned.
///
/// The bracket ends with `kani::internal::clause_effects_check(value)`, which checks that the
/// evaluation left the memory of the program unchanged (see `clause_effects_enter` in
/// `kani_core`) and returns the value. It comes after the clause's temporaries are dropped, so
/// that a write that their destructor undoes (e.g. the borrow flag of a `RefCell`) is not an
/// effect, and a persistent write by a temporary's destructor is caught.
///
/// While a clause is being evaluated, calls to the function whose contract is
/// currently under verification are dispatched to its *original body* instead
/// of its contract *check* (see `FunctionWithContractPass::set_mode` in the
/// Kani compiler).
///
/// The counter is decremented via an RAII guard rather than a direct call so
/// the balancing `exit_contract_clause()` also runs on early exit from the
/// enclosing function (e.g. an `?` or `return` inside `#expr`) and on
/// unwinding panics; otherwise the counter could stay nonzero and mis-
/// dispatch subsequent calls. The guard's `Drop` runs when the block scope
/// ends, i.e. after `#expr` has been fully evaluated.
///
/// `#expr` is bound with an assignment rather than a `let` initializer or tail
/// expression: an assignment parses block-like expressions followed by an operator
/// (e.g. `#[kani::modifies({ .. } as *const _)]`) and does not extend the lifetime
/// of temporaries in `#expr`, so they drop before `clause_effects_check`.
pub fn bracket_clause_expr(expr: proc_macro2::TokenStream) -> proc_macro2::TokenStream {
    let guard = clause_local("__kani_clause_guard");
    let value = clause_local("__kani_clause_value");
    quote::quote!({
        let mut #guard = kani::internal::enter_contract_clause_guard();
        let #value;
        #value = #expr;
        let #value = kani::internal::clause_effects_check(#value);
        #guard.done = true;
        #value
    })
}

/// The identifier of a local that the brackets of the contract macros declare around the tokens
/// of a clause, such as the clause guard. It has mixed-site hygiene, so that the tokens of the
/// clause, and the macros that they call, cannot name the local: a clause that marks the guard
/// as done and then returns early would skip its evaluation without a failure.
pub fn clause_local(name: &str) -> Ident {
    Ident::new(name, Span::mixed_site())
}

/// Wrap a contract clause *statement* (e.g. `kani::assume(#cond);` or
/// `kani::assert(#cond, ..);`) in a scope that increments the clause-depth
/// counter for its duration, via the same RAII guard as [`bracket_clause_expr`].
///
/// Unlike [`bracket_clause_expr`], the clause expression is left in place as a
/// direct argument to `assume`/`assert` rather than moved behind a wrapper
/// block. This preserves its span, so that a non-`bool` clause reports the
/// type error on the offending sub-expression rather than on the generated
/// wrapper (see tests/ui/function-contracts/non_bool_contracts.rs and
/// https://github.com/model-checking/kani/issues/3009). The guard is still
/// dropped on all exits from the scope, including unwinding.
pub fn bracket_clause_stmt(
    expr: proc_macro2::TokenStream,
    stmt: proc_macro2::TokenStream,
) -> proc_macro2::TokenStream {
    let guard = clause_local("__kani_clause_guard");
    let reject_moves = reject_moves(expr);
    quote::quote!({
        #reject_moves
        let mut #guard = kani::internal::enter_contract_clause_guard();
        #stmt
        kani::internal::clause_effects_check(());
        #guard.done = true;
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `bracket_clause_expr` assigns the expression before calling `clause_effects_check`, so
    /// temporaries created while evaluating the clause drop before the side-effect check runs.
    #[test]
    fn bracket_clause_expr_assigns_before_effects_check() {
        let bracketed = bracket_clause_expr(quote::quote!(&*Guard as *const u8)).to_string();
        let assign_pos = bracketed.find('=').expect("assignment should be present");
        let check_pos =
            bracketed.find("clause_effects_check").expect("clause_effects_check should be present");
        assert!(assign_pos < check_pos, "expected assignment before clause_effects_check");
        assert!(
            bracketed.contains("let __kani_clause_value ; __kani_clause_value ="),
            "expected uninitialized local followed by assignment, got: {bracketed}"
        );
    }

    /// `reject_moves` checks clause expressions in a dead `FnMut` closure so moving captured
    /// variables such as `self` fails borrow checking without rejecting mutable borrows.
    #[test]
    fn reject_moves_uses_dead_fn_mut_closure() {
        let stmt = reject_moves(quote::quote!(self.into_raw() != 0)).to_string();
        assert!(stmt.contains("if false"), "got: {stmt}");
        assert!(stmt.contains("& mut dyn FnMut ()"), "got: {stmt}");
        assert!(stmt.contains("self . into_raw () != 0"), "got: {stmt}");
    }
}
