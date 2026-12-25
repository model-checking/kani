// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Reject the expressions that leave a contract clause before it produces its value: `return`,
//! the `?` operator, and a `break` or `continue` to a loop outside of the clause. The contract
//! macros evaluate a clause inside the code that they generate, so such an expression would
//! return from that code, or jump in it, and skip the rest of the contract
//! (<https://github.com/model-checking/kani/issues/5364>).
//!
//! The check is syntactic. It does not look into nested closures, `async` blocks, `const`
//! blocks and items, whose `return` and `?` belong to them. It looks into the arguments of a
//! macro call that parse as expressions, with the syntax of `matches!` (an expression and a
//! pattern with a guard) or with the syntax of `vec![value; count]`. It leaves the arguments of
//! other macro calls, which it cannot parse, to the checks after macro expansion: the run-time
//! check of the clause guard (see `ContractClauseGuard` in `kani_core`) for function contracts,
//! and `ClauseEffectPass` for loop contracts. These also catch an early exit that a macro
//! produces.

use proc_macro2::Span;
use syn::parse::ParseStream;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Expr, Lifetime, Macro, Pat, Token};

/// The first expression in `expr` that leaves the clause `clause`, if any.
pub fn early_exit_error(expr: &Expr, clause: &str) -> Option<EarlyExit> {
    let mut finder = ExitFinder { clause, targets: vec![], error: None };
    finder.visit_expr(expr);
    finder.error
}

/// Like [`early_exit_error`], for the body of a closure clause (`ensures`): a `return` in it
/// returns from the closure, which is the value of the clause, so only the `?` operator and the
/// jumps to loops outside of the closure leave the clause. The closure must return `bool`, so
/// `?` does not type-check anyway, but this gives a clear error.
pub fn early_exit_error_in_closure_body(body: &Expr, clause: &str) -> Option<EarlyExit> {
    let mut finder = ExitFinder { clause, targets: vec![Target::Closure], error: None };
    finder.visit_expr(body);
    finder.error
}

/// An expression that leaves a clause.
pub struct EarlyExit {
    span: Span,
    message: String,
}

impl EarlyExit {
    /// Report the error. The caller then returns the item unchanged, so that the error is the
    /// only one.
    pub fn emit(self) {
        self.span
            .unwrap()
            .error(self.message)
            .help(
                "a contract clause must evaluate to a value. For a fallible helper, write e.g. \
                 `matches!(helper(x), Some(v) if v > 0)` or `helper(x).is_some_and(|v| v > 0)`",
            )
            .emit();
    }
}

/// Something inside the clause that a `break` or `continue` can target, or the closure of a
/// closure clause, which a `return` can leave.
enum Target {
    /// A loop, with its label if it has one.
    Loop(Option<Lifetime>),
    /// A labeled block, which only a `break` naming it can target.
    Block(Lifetime),
    /// The closure of a closure clause.
    Closure,
}

struct ExitFinder<'a> {
    clause: &'a str,
    targets: Vec<Target>,
    error: Option<EarlyExit>,
}

impl ExitFinder<'_> {
    fn report(&mut self, span: Span, what: &str) {
        if self.error.is_none() {
            let message = if self.clause == "old" {
                format!("{what} cannot be used in an `old` expression")
            } else {
                format!("{what} cannot be used in a `{}` clause", self.clause)
            };
            self.error = Some(EarlyExit { span, message });
        }
    }

    fn in_closure(&self) -> bool {
        self.targets.iter().any(|target| matches!(target, Target::Closure))
    }

    /// Whether a `break` (`is_break`) or a `continue` with `label` targets a loop or a labeled
    /// block of the clause.
    fn has_target(&self, label: Option<&Lifetime>, is_break: bool) -> bool {
        for target in self.targets.iter().rev() {
            match (target, label) {
                // A jump cannot leave a closure.
                (Target::Closure, _) => return false,
                (Target::Loop(_), None) => return true,
                (Target::Loop(Some(name)), Some(label)) if name.ident == label.ident => {
                    return true;
                }
                (Target::Block(name), Some(label)) if is_break && name.ident == label.ident => {
                    return true;
                }
                _ => {}
            }
        }
        false
    }

    fn visit_loop_body<F: FnOnce(&mut Self)>(&mut self, label: Option<&syn::Label>, body: F) {
        self.targets.push(Target::Loop(label.map(|label| label.name.clone())));
        body(self);
        self.targets.pop();
    }
}

/// The expressions in the arguments of a macro with the syntax of `matches!` or `assert_matches!`:
/// an expression, a pattern with an optional guard, and optional expressions, such as the message
/// of `assert_matches!`.
fn parse_pattern_args(input: ParseStream) -> syn::Result<Vec<Expr>> {
    let mut exprs = vec![input.parse::<Expr>()?];
    input.parse::<Token![,]>()?;
    Pat::parse_multi_with_leading_vert(input)?;
    if input.parse::<Option<Token![if]>>()?.is_some() {
        exprs.push(input.parse()?);
    }
    while input.parse::<Option<Token![,]>>()?.is_some() && !input.is_empty() {
        exprs.push(input.parse()?);
    }
    if input.is_empty() { Ok(exprs) } else { Err(input.error("unexpected tokens")) }
}

/// The expressions in the arguments of a macro with the syntax of `vec![value; count]`.
fn parse_repeat_args(input: ParseStream) -> syn::Result<Vec<Expr>> {
    let value = input.parse::<Expr>()?;
    input.parse::<Token![;]>()?;
    let count = input.parse::<Expr>()?;
    if input.is_empty() { Ok(vec![value, count]) } else { Err(input.error("unexpected tokens")) }
}

impl<'ast> Visit<'ast> for ExitFinder<'_> {
    fn visit_expr_return(&mut self, expr: &'ast syn::ExprReturn) {
        if !self.in_closure() {
            self.report(expr.span(), "`return`");
        }
        syn::visit::visit_expr_return(self, expr);
    }

    fn visit_expr_try(&mut self, expr: &'ast syn::ExprTry) {
        self.report(expr.question_token.span(), "the `?` operator");
        syn::visit::visit_expr_try(self, expr);
    }

    fn visit_expr_break(&mut self, expr: &'ast syn::ExprBreak) {
        if !self.has_target(expr.label.as_ref(), true) {
            self.report(expr.span(), "a `break` that leaves the clause");
        }
        syn::visit::visit_expr_break(self, expr);
    }

    fn visit_expr_continue(&mut self, expr: &'ast syn::ExprContinue) {
        if !self.has_target(expr.label.as_ref(), false) {
            self.report(expr.span(), "a `continue` that leaves the clause");
        }
        syn::visit::visit_expr_continue(self, expr);
    }

    fn visit_expr_loop(&mut self, expr: &'ast syn::ExprLoop) {
        self.visit_loop_body(expr.label.as_ref(), |this| this.visit_block(&expr.body));
    }

    fn visit_expr_while(&mut self, expr: &'ast syn::ExprWhile) {
        // The condition is evaluated in each iteration, so a `break` in it targets the loop.
        self.visit_loop_body(expr.label.as_ref(), |this| {
            this.visit_expr(&expr.cond);
            this.visit_block(&expr.body);
        });
    }

    fn visit_expr_for_loop(&mut self, expr: &'ast syn::ExprForLoop) {
        // The iterator is evaluated once, before the loop.
        self.visit_expr(&expr.expr);
        self.visit_loop_body(expr.label.as_ref(), |this| this.visit_block(&expr.body));
    }

    fn visit_expr_block(&mut self, expr: &'ast syn::ExprBlock) {
        if let Some(label) = &expr.label {
            self.targets.push(Target::Block(label.name.clone()));
            self.visit_block(&expr.block);
            self.targets.pop();
        } else {
            self.visit_block(&expr.block);
        }
    }

    // A `return` or `?` in these belongs to them.
    fn visit_expr_closure(&mut self, _: &'ast syn::ExprClosure) {}
    fn visit_expr_async(&mut self, _: &'ast syn::ExprAsync) {}
    fn visit_expr_const(&mut self, _: &'ast syn::ExprConst) {}
    fn visit_item(&mut self, _: &'ast syn::Item) {}

    // The arguments of a macro call that it cannot parse are left to the checks after macro
    // expansion (see the module documentation): a scan of their tokens cannot tell a `return` or
    // a `?` in a closure from one that leaves the clause.
    fn visit_macro(&mut self, mac: &'ast Macro) {
        let args = mac
            .parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated)
            .map(|args| args.into_iter().collect())
            .or_else(|_| mac.parse_body_with(parse_pattern_args))
            .or_else(|_| mac.parse_body_with(parse_repeat_args));
        if let Ok(args) = args {
            args.iter().for_each(|arg| self.visit_expr(arg));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use syn::parse_quote;

    fn rejects(expr: Expr) -> bool {
        early_exit_error(&expr, "requires").is_some()
    }

    #[test]
    fn rejects_exits() {
        assert!(rejects(parse_quote!(helper(x)? > 0)));
        assert!(rejects(parse_quote!({
            if x == 0 {
                return None;
            }
            true
        })));
        assert!(rejects(parse_quote!({
            break;
        })));
        assert!(rejects(parse_quote!({
            continue;
        })));
        assert!(rejects(parse_quote!(loop {
            break 'outer;
        })));
        assert!(rejects(parse_quote!(assert_eq!(f(x)?, 1))));
        assert!(rejects(parse_quote!(matches!(f(x)?, Some(_)))));
        assert!(rejects(parse_quote!(matches!(Some(x), Some(v) if helper(v)? > 0))));
        assert!(rejects(parse_quote!(matches!(Some(x), Some(v) if { return true; }))));
        assert!(rejects(parse_quote!(assert_matches!(x, Some(_), "{}", f(x)?))));
        assert!(rejects(parse_quote!(vec![f(x)?; 2].is_empty())));
    }

    #[test]
    fn accepts_inner_jumps_and_closures() {
        assert!(!rejects(parse_quote!(helper(x).is_some_and(|v| v > 0))));
        assert!(!rejects(parse_quote!(matches!(helper(x), Some(v) if v > 0))));
        assert!(!rejects(parse_quote!(matches!(Some(1u8), Some(v) if (|| { return v > 0; })()))));
        assert!(!rejects(parse_quote!(matches!(x, Some(v) if (|| -> Option<u8> {
            Some(helper(v)?)
        })()
        .is_some()))));
        assert!(!rejects(parse_quote!(v.iter().all(|x| {
            if *x == 0 {
                return false;
            }
            true
        }))));
        assert!(!rejects(parse_quote!(loop {
            break true;
        })));
        assert!(!rejects(parse_quote!('a: loop {
            loop {
                break 'a true;
            }
        })));
        assert!(!rejects(parse_quote!('b: {
            if x {
                break 'b false;
            }
            true
        })));
        assert!(!rejects(parse_quote!({
            let mut i = 0;
            while i < 3 {
                i += 1;
                continue;
            }
            true
        })));
        assert!(!rejects(parse_quote!({
            fn f() -> Option<u8> {
                Some(g()?)
            }
            f().is_some()
        })));
    }

    #[test]
    fn closure_body() {
        let body: Expr = parse_quote!({
            if r.is_none() {
                return false;
            }
            true
        });
        assert!(early_exit_error_in_closure_body(&body, "ensures").is_none());
        let body: Expr = parse_quote!(r.checked_add(1)? > 0);
        assert!(early_exit_error_in_closure_body(&body, "ensures").is_some());
        let body: Expr = parse_quote!({
            break;
        });
        assert!(early_exit_error_in_closure_body(&body, "ensures").is_some());
    }
}
