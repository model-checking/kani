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
//! macro call that parse as expressions, and otherwise scans the tokens of the call for `return`
//! and `?`. The run-time check of the clause guard (see `ContractClauseGuard` in `kani_core`)
//! catches an early exit that the macro hides from this check.

use proc_macro2::{Span, TokenStream, TokenTree};
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Expr, Lifetime, Macro, Token};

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

    /// The tokens of a macro call that does not parse as expressions: reject `return` and `?`.
    fn scan_tokens(&mut self, tokens: TokenStream) {
        for token in tokens {
            match token {
                TokenTree::Ident(ident) if ident == "return" && !self.in_closure() => {
                    self.report(ident.span(), "`return`")
                }
                TokenTree::Punct(punct) if punct.as_char() == '?' => {
                    self.report(punct.span(), "the `?` operator")
                }
                TokenTree::Group(group) => self.scan_tokens(group.stream()),
                _ => {}
            }
        }
    }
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

    fn visit_macro(&mut self, mac: &'ast Macro) {
        match mac.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated) {
            Ok(args) => args.iter().for_each(|arg| self.visit_expr(arg)),
            Err(_) => self.scan_tokens(mac.tokens.clone()),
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
    }

    #[test]
    fn accepts_inner_jumps_and_closures() {
        assert!(!rejects(parse_quote!(helper(x).is_some_and(|v| v > 0))));
        assert!(!rejects(parse_quote!(matches!(helper(x), Some(v) if v > 0))));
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
