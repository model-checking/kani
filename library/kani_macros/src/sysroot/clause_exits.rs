// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Rejects control flow that would leave the code Kani generates around a clause.
//!
//! Kani evaluates the expression of a clause inside code that it generates: the closures that
//! check, replace or assert a function contract, or the function that contains a loop with a loop
//! contract, where the bindings of `loop_modifies`, `loop_decreases`, `on_entry` and `prev` come
//! right before the loop. A `?`, `return`, `yield` or `.await` in the expression, or a `break` or
//! `continue` to a loop or block outside of it, would leave that code early. The checks that come
//! after the clause, and the body of the function or the loop, would then be skipped on that path,
//! so the verification would miss the failures they contain.
//!
//! Control flow inside a closure or an `async` block of the expression is allowed, since it only
//! leaves that closure or block: for example a `return` in the closure of an `ensures` clause. The
//! argument of a call whose value Kani computes on its own, outside of the clause (`old` in an
//! `ensures` clause, `on_entry` and `prev` in a `loop_invariant` clause), is checked even inside a
//! closure. The arguments of a macro are checked too.
//!
//! A macro whose own expansion contains such control flow, e.g. a `return`, is not visible to this
//! check. Function contracts evaluate the conditions of `requires`, `panics_if` and
//! `panics_only_if` clauses and the arguments of `old` in closures of their own (see
//! `contracts::helpers::in_own_closure`), so that such control flow only leaves that closure there.
//! The targets of `modifies` clauses and the clauses of loop contracts are evaluated without one.
//! A closure would change what a `modifies` target borrows. A loop clause is evaluated in the
//! function that contains the loop, which may be a `const fn`, where a closure cannot be called. A
//! `loop_decreases` measure that a call computes is computed once, before the loop, so that its
//! decreases check fails. And with nested loops, clauses in closures gave CBMC a dead object in the
//! write set of the outer loop.
//!
//! So the code that evaluates such a clause is put between the markers of a region (see
//! [clause_region]), and the compiler checks, after the expansion of all macros, that every path
//! from the start of a region reaches its end, unless it stops with a panic (see
//! `kani_middle::clause_exits` in the compiler). This check reports the control flow that it sees
//! here first, at its token.

use proc_macro2::{Span, TokenStream, TokenTree};
use quote::{quote, quote_spanned};
use std::sync::atomic::{AtomicUsize, Ordering};
use syn::parse::{Parse, ParseStream};
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{Expr, Token};

/// Check that `expr`, the expression of a `#[kani::<clause>]` clause, has no control flow that
/// leaves it (see the module documentation). `is_lifted` selects the calls whose argument Kani
/// evaluates outside of the clause; it must be the rule of the code that moves them out, so that
/// the check sees exactly the calls that are moved. Returns one error with every offending token.
pub fn reject_early_exits(
    clause: &str,
    expr: &Expr,
    is_lifted: &dyn Fn(&syn::ExprCall) -> bool,
) -> syn::Result<()> {
    let mut finder = ExitFinder::new(clause, is_lifted);
    finder.visit_expr(expr);
    finder.error.map_or(Ok(()), Err)
}

/// For the clauses whose calls are all evaluated in the clause.
pub fn no_lifted_calls(_: &syn::ExprCall) -> bool {
    false
}

/// Combine the results of several checks into one, with every error.
pub fn all(results: impl IntoIterator<Item = syn::Result<()>>) -> syn::Result<()> {
    let mut errors: Option<syn::Error> = None;
    for error in results.into_iter().filter_map(Result::err) {
        match &mut errors {
            Some(errors) => errors.combine(error),
            None => errors = Some(error),
        }
    }
    errors.map_or(Ok(()), Err)
}

/// The kinds of clauses whose evaluation Kani puts in a region (see [clause_region]). The kind of a
/// region is the remainder of its identifier by [CLAUSE_KINDS], which the compiler decodes with the
/// same values (`kani_middle::clause_exits`) to name the clause in its error.
#[derive(Clone, Copy)]
pub enum ClauseKind {
    Modifies = 0,
    LoopModifies = 1,
    LoopDecreases = 2,
    OnEntry = 3,
    Prev = 4,
    LoopInvariant = 5,
}

/// The number of kinds of [ClauseKind].
const CLAUSE_KINDS: usize = 8;

/// The number of regions created so far, which makes the identifier of each region unique in the
/// crate, and so in the function that contains it.
static REGIONS: AtomicUsize = AtomicUsize::new(0);

/// The definitions of the markers of the regions, which the code that contains regions must have
/// in scope. A marker does nothing: the compiler only looks for its calls.
pub fn clause_marker_fns() -> TokenStream {
    quote!(
        #[inline(never)]
        #[kanitool::fn_marker = "kani_clause_start"]
        const fn kani_clause_start(_region: usize) {}
        #[inline(never)]
        #[kanitool::fn_marker = "kani_clause_end"]
        const fn kani_clause_end(_region: usize) {}
    )
}

/// Put the statements `stmts`, which evaluate a clause of kind `kind` at `span`, in a region: a
/// call of `kani_clause_start` before them and a call of `kani_clause_end` after them, with the
/// same identifier. The compiler checks that every path from the start reaches the end, so that the
/// evaluation of the clause cannot leave the code that Kani generates for it through control flow
/// that a macro expansion produces. The bindings of `stmts` stay in scope after the region.
pub fn clause_region(kind: ClauseKind, span: Span, stmts: TokenStream) -> TokenStream {
    let region = REGIONS.fetch_add(1, Ordering::Relaxed) * CLAUSE_KINDS + kind as usize;
    let span = span.resolved_at(Span::call_site());
    quote_spanned!(span=> kani_clause_start(#region); #stmts kani_clause_end(#region);)
}

/// Like [clause_region], for an expression `expr`, whose value the result has.
pub fn clause_region_expr(kind: ClauseKind, span: Span, expr: TokenStream) -> TokenStream {
    let value = quote_spanned!(span.resolved_at(Span::call_site())=> __kani_clause_region_value);
    let stmts = quote!(let #value = #expr;);
    let region = clause_region(kind, span, stmts);
    quote!({ #region #value })
}

struct ExitFinder<'a> {
    clause: &'a str,
    is_lifted: &'a dyn Fn(&syn::ExprCall) -> bool,
    /// The number of closures, `async` blocks and items of the expression that enclose the current
    /// expression. Control flow inside them stays inside them.
    nested: usize,
    /// The number of loops of the expression that enclose the current expression.
    loops: usize,
    /// The labels of the loops and blocks of the expression that enclose the current expression.
    labels: Vec<syn::Ident>,
    /// The function, if the expression is the argument of a lifted call.
    lifted_call: Option<String>,
    error: Option<syn::Error>,
}

impl<'a> ExitFinder<'a> {
    fn new(clause: &'a str, is_lifted: &'a dyn Fn(&syn::ExprCall) -> bool) -> Self {
        ExitFinder {
            clause,
            is_lifted,
            nested: 0,
            loops: 0,
            labels: Vec::new(),
            lifted_call: None,
            error: None,
        }
    }

    fn add_error(&mut self, error: syn::Error) {
        match &mut self.error {
            Some(previous) => previous.combine(error),
            None => self.error = Some(error),
        }
    }

    /// Reports `what` at `span`, unless the current expression is inside a closure, an `async`
    /// block or an item of the clause.
    fn report(&mut self, span: Span, what: &str, outside: &str) {
        if self.nested == 0 {
            let message = format!(
                "{what} is not allowed {}: it would leave the code that Kani generates for the \
                 clause, so the code after the clause would not be verified on that path",
                self.place(outside)
            );
            // At the token, but resolved as the macro call: the error's `::core::compile_error!`
            // must resolve in crates of the 2015 edition, where `::core` names the crate root.
            let span = span.resolved_at(Span::call_site());
            self.add_error(syn::Error::new(span, message));
        }
    }

    /// Reports an exit from the code of the clause (`?`, `return`, `yield` or `.await`), which a
    /// closure or an `async` block within the clause may contain.
    fn report_exit(&mut self, span: Span, what: &str) {
        self.report(span, what, " outside of a closure or an `async` block");
    }

    /// Reports a `break` or `continue` in the tokens of a macro whose arguments are not
    /// expressions, where its target is not known.
    fn report_unknown_jump(&mut self, span: Span, keyword: &str) {
        if self.nested == 0 {
            let message = format!(
                "`{keyword}` is not allowed in the arguments of a macro that are not expressions, \
                 {}: Kani cannot tell whether it leaves the code that Kani generates for the \
                 clause, which would skip the code after the clause on that path",
                self.place("")
            );
            self.add_error(syn::Error::new(span.resolved_at(Span::call_site()), message));
        }
    }

    /// Where the current expression is, for an error: the clause, or the argument of a lifted call.
    fn place(&self, outside: &str) -> String {
        match &self.lifted_call {
            Some(call) => format!(
                "in the argument of `{call}` in a `#[kani::{}]` clause, which Kani evaluates \
                 outside of the clause, even inside a closure or an `async` block",
                self.clause
            ),
            None => format!("in a `#[kani::{}]` clause{outside}", self.clause),
        }
    }

    /// Visits a closure, an `async` block or an item, whose control flow stays inside it.
    fn visit_nested(&mut self, visit: impl FnOnce(&mut Self)) {
        let loops = std::mem::take(&mut self.loops);
        let labels = std::mem::take(&mut self.labels);
        self.nested += 1;
        visit(self);
        self.nested -= 1;
        self.loops = loops;
        self.labels = labels;
    }

    /// Visits the body of a loop or a labeled block of the clause.
    fn visit_scope(
        &mut self,
        label: Option<&syn::Label>,
        is_loop: bool,
        visit: impl FnOnce(&mut Self),
    ) {
        let labels = self.labels.len();
        if let Some(label) = label {
            self.labels.push(label.name.ident.clone());
        }
        self.loops += usize::from(is_loop);
        visit(self);
        self.loops -= usize::from(is_loop);
        self.labels.truncate(labels);
    }

    /// Whether a `break` or `continue` with `label` leaves the clause.
    fn leaves(&self, label: Option<&syn::Lifetime>) -> bool {
        match label {
            Some(label) => !self.labels.contains(&label.ident),
            None => self.loops == 0,
        }
    }

    /// Checks the tokens of a macro whose arguments are not expressions. Neither a closure nor a
    /// loop in them is recognized, so the control flow inside them is reported as well, and so is
    /// every `break` and `continue`.
    fn scan_tokens(&mut self, tokens: TokenStream) {
        let tokens: Vec<TokenTree> = tokens.into_iter().collect();
        for (i, token) in tokens.iter().enumerate() {
            let after_dot =
                i > 0 && matches!(&tokens[i - 1], TokenTree::Punct(p) if p.as_char() == '.');
            match token {
                TokenTree::Group(group) => self.scan_tokens(group.stream()),
                // `?Sized` is a bound, not the `?` operator.
                TokenTree::Punct(p)
                    if p.as_char() == '?'
                        && !matches!(tokens.get(i + 1), Some(TokenTree::Ident(next)) if next == "Sized") =>
                {
                    self.report_exit(p.span(), "the `?` operator")
                }
                TokenTree::Ident(ident) if ident == "return" => {
                    self.report_exit(ident.span(), "`return`")
                }
                TokenTree::Ident(ident) if ident == "yield" => {
                    self.report_exit(ident.span(), "`yield`")
                }
                TokenTree::Ident(ident) if ident == "await" && after_dot => {
                    self.report_exit(ident.span(), "`.await`")
                }
                TokenTree::Ident(ident) if ident == "break" || ident == "continue" => {
                    self.report_unknown_jump(ident.span(), &ident.to_string())
                }
                _ => {}
            }
        }
    }
}

impl<'ast> Visit<'ast> for ExitFinder<'_> {
    fn visit_expr_try(&mut self, expr: &'ast syn::ExprTry) {
        self.report_exit(expr.question_token.span, "the `?` operator");
        visit::visit_expr_try(self, expr);
    }

    fn visit_expr_return(&mut self, expr: &'ast syn::ExprReturn) {
        self.report_exit(expr.return_token.span, "`return`");
        visit::visit_expr_return(self, expr);
    }

    fn visit_expr_yield(&mut self, expr: &'ast syn::ExprYield) {
        self.report_exit(expr.yield_token.span, "`yield`");
        visit::visit_expr_yield(self, expr);
    }

    fn visit_expr_await(&mut self, expr: &'ast syn::ExprAwait) {
        self.report_exit(expr.await_token.span, "`.await`");
        visit::visit_expr_await(self, expr);
    }

    fn visit_expr_break(&mut self, expr: &'ast syn::ExprBreak) {
        if self.leaves(expr.label.as_ref()) {
            self.report(
                expr.break_token.span,
                "`break` to a loop or block outside of the clause",
                "",
            );
        }
        visit::visit_expr_break(self, expr);
    }

    fn visit_expr_continue(&mut self, expr: &'ast syn::ExprContinue) {
        if self.leaves(expr.label.as_ref()) {
            self.report(expr.continue_token.span, "`continue` to a loop outside of the clause", "");
        }
        visit::visit_expr_continue(self, expr);
    }

    fn visit_expr_loop(&mut self, expr: &'ast syn::ExprLoop) {
        self.visit_scope(expr.label.as_ref(), true, |this| this.visit_block(&expr.body));
    }

    fn visit_expr_while(&mut self, expr: &'ast syn::ExprWhile) {
        self.visit_scope(expr.label.as_ref(), true, |this| {
            this.visit_expr(&expr.cond);
            this.visit_block(&expr.body);
        });
    }

    fn visit_expr_for_loop(&mut self, expr: &'ast syn::ExprForLoop) {
        // The iterator is evaluated before the loop.
        self.visit_expr(&expr.expr);
        self.visit_scope(expr.label.as_ref(), true, |this| this.visit_block(&expr.body));
    }

    fn visit_expr_block(&mut self, expr: &'ast syn::ExprBlock) {
        self.visit_scope(expr.label.as_ref(), false, |this| this.visit_block(&expr.block));
    }

    fn visit_expr_closure(&mut self, expr: &'ast syn::ExprClosure) {
        self.visit_nested(|this| visit::visit_expr_closure(this, expr));
    }

    fn visit_expr_async(&mut self, expr: &'ast syn::ExprAsync) {
        self.visit_nested(|this| visit::visit_expr_async(this, expr));
    }

    fn visit_item(&mut self, item: &'ast syn::Item) {
        self.visit_nested(|this| visit::visit_item(this, item));
    }

    fn visit_expr_call(&mut self, expr: &'ast syn::ExprCall) {
        if (self.is_lifted)(expr) {
            // Kani evaluates the argument on its own, before the loop or the function call, so
            // it is checked as a clause of its own, wherever the call is.
            let call = match expr.func.as_ref() {
                Expr::Path(path) => {
                    let names = path.path.segments.iter().map(|seg| seg.ident.to_string());
                    let leading = if path.path.leading_colon.is_some() { "::" } else { "" };
                    format!("{leading}{}", names.collect::<Vec<_>>().join("::"))
                }
                _ => "the function".to_string(),
            };
            for arg in &expr.args {
                let mut finder = ExitFinder::new(self.clause, self.is_lifted);
                finder.lifted_call = Some(call.clone());
                finder.visit_expr(arg);
                if let Some(error) = finder.error {
                    self.add_error(error);
                }
            }
        } else {
            visit::visit_expr_call(self, expr);
        }
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        let name = mac.path.segments.last().map(|segment| segment.ident.to_string());
        if matches!(name.as_deref(), Some("forall" | "exists"))
            && let Ok(quantifier) = mac.parse_body::<Quantifier>()
        {
            // The bounds are evaluated in the clause, the predicate in a closure.
            if let Some((lower, upper)) = &quantifier.bounds {
                self.visit_expr(lower);
                self.visit_expr(upper);
            }
            self.visit_nested(|this| this.visit_expr(&quantifier.predicate));
        } else if matches!(
            name.as_deref(),
            Some("matches" | "assert_matches" | "debug_assert_matches")
        ) && let Ok(args) = mac.parse_body::<MatchesArgs>()
        {
            // The pattern has no control flow; the guard is evaluated in the clause.
            self.visit_expr(&args.scrutinee);
            if let Some(guard) = &args.guard {
                self.visit_expr(guard);
            }
            for arg in &args.rest {
                self.visit_expr(arg);
            }
        } else if let Ok(args) =
            mac.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated)
        {
            for arg in &args {
                self.visit_expr(arg);
            }
        } else {
            self.scan_tokens(mac.tokens.clone());
        }
    }
}

/// The arguments of `matches!`, `assert_matches!` and `debug_assert_matches!`: an expression, a
/// pattern with an optional guard, and then the format arguments of the assertions.
struct MatchesArgs {
    scrutinee: Expr,
    guard: Option<Expr>,
    rest: Punctuated<Expr, Token![,]>,
}

impl Parse for MatchesArgs {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let scrutinee = input.parse()?;
        input.parse::<Token![,]>()?;
        syn::Pat::parse_multi_with_leading_vert(input)?;
        let guard = if input.parse::<Option<Token![if]>>()?.is_some() {
            Some(input.parse()?)
        } else {
            None
        };
        let rest = if input.parse::<Option<Token![,]>>()?.is_some() {
            Punctuated::parse_terminated(input)?
        } else {
            Punctuated::new()
        };
        Ok(MatchesArgs { scrutinee, guard, rest })
    }
}

/// The argument of `kani::forall!` and `kani::exists!`: `|i in (lower, upper)| predicate`, with an
/// optional type after `i`, or `|i| predicate`.
struct Quantifier {
    bounds: Option<(Expr, Expr)>,
    predicate: Expr,
}

impl Parse for Quantifier {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        input.parse::<Token![|]>()?;
        input.parse::<syn::Ident>()?;
        if input.peek(Token![:]) {
            input.parse::<Token![:]>()?;
            input.parse::<TokenTree>()?;
        }
        let bounds = if input.peek(Token![in]) {
            input.parse::<Token![in]>()?;
            let content;
            syn::parenthesized!(content in input);
            let lower = content.parse()?;
            content.parse::<Token![,]>()?;
            let upper = content.parse()?;
            Some((lower, upper))
        } else {
            None
        };
        input.parse::<Token![|]>()?;
        Ok(Quantifier { bounds, predicate: input.parse()? })
    }
}

#[cfg(test)]
mod tests {
    use super::super::contracts::is_old_call;
    use super::super::loop_contracts::is_lifted_by_loop_invariant;
    use super::*;
    use syn::parse_quote;

    /// The number of errors for `expr` as the expression of a `#[kani::<clause>]` clause.
    fn errors(clause: &str, expr: Expr, is_lifted: &dyn Fn(&syn::ExprCall) -> bool) -> usize {
        reject_early_exits(clause, &expr, is_lifted)
            .err()
            .map_or(0, |error| error.into_iter().count())
    }

    #[test]
    fn rejects_control_flow_that_leaves_the_clause() {
        let cases: Vec<(Expr, usize)> = vec![
            (parse_quote!(c? || true), 1),
            (
                parse_quote!({
                    if c {
                        return false;
                    }
                    true
                }),
                1,
            ),
            (parse_quote!(f().await), 1),
            (
                parse_quote!({
                    yield 1;
                    true
                }),
                1,
            ),
            (parse_quote!(a? && b?), 2),
            // In the arguments of a macro, also when they are not expressions.
            (parse_quote!(matches!(c?, Some(_))), 1),
            (parse_quote!(matches!(c, Some(x) if x? > 0)), 1),
            (parse_quote!(matches!((), () if { break 'outer; true })), 1),
            (parse_quote!(matches!((), () if { continue; true })), 1),
            (parse_quote!(assert_matches!(c, Some(_), "{}", d?)), 1),
            (parse_quote!(guard!(c => { break; })), 1),
            (parse_quote!(guard!(c => { continue 'outer; })), 1),
            // In the bounds of a quantifier, which are not in its closure.
            (parse_quote!(kani::forall!(|i in (0, n?)| i < n)), 1),
            (parse_quote!(kani::exists!(|i: u8 in (0, { return true; })| i < n)), 1),
            // To a loop or a block outside of the clause.
            (parse_quote!(if c { break } else { n }), 1),
            (
                parse_quote!({
                    if c {
                        continue;
                    }
                    n
                }),
                1,
            ),
            (parse_quote!('a: { break 'b 1 }), 1),
            (
                parse_quote!(loop {
                    (|| 0)();
                    break 'outer;
                }),
                1,
            ),
        ];
        for (expr, count) in cases {
            assert_eq!(
                errors("requires", expr.clone(), &no_lifted_calls),
                count,
                "{}",
                quote::quote!(#expr)
            );
        }
    }

    #[test]
    fn rejects_control_flow_in_lifted_arguments_everywhere() {
        let ensures = |expr: Expr| errors("ensures", expr, &is_old_call);
        assert_eq!(ensures(parse_quote!(|r| old(x?) == *r)), 1);
        assert_eq!(ensures(parse_quote!(|r| (|| old(x?))() == *r)), 1);
        assert_eq!(ensures(parse_quote!(|r| old(x) == *r)), 0);
        // `old` moves only `old(..)`, not `::old(..)`, which stays in the closure.
        assert_eq!(ensures(parse_quote!(|r| (|| ::old(x?))() == *r)), 0);
        let invariant = |expr: Expr| errors("loop_invariant", expr, &is_lifted_by_loop_invariant);
        assert_eq!(invariant(parse_quote!(i < on_entry(n?))), 1);
        assert_eq!(
            invariant(parse_quote!(
                (|| prev({
                    return 0;
                }))()
                    < i
            )),
            1
        );
        // The loop invariant moves calls whatever their leading `::`, `Self` type or generic
        // arguments, inside closures too.
        assert_eq!(invariant(parse_quote!((|| ::on_entry(n?))() < i)), 1);
        assert_eq!(invariant(parse_quote!((|| ::prev(n?))() < i)), 1);
        assert_eq!(invariant(parse_quote!((|| <T>::on_entry(n?))() < i)), 1);
        assert_eq!(invariant(parse_quote!((|| on_entry::<u8>(n?))() < i)), 1);
        // A path of several segments is not moved.
        assert_eq!(invariant(parse_quote!((|| crate::on_entry(n?))() < i)), 0);
        // A function of the same name is lifted only in the clause kinds that lift it.
        assert_eq!(errors("requires", parse_quote!(|| old(x?)), &no_lifted_calls), 0);
    }

    #[test]
    fn accepts_control_flow_that_stays_in_the_clause() {
        let cases: Vec<Expr> = vec![
            parse_quote!((|| -> Option<bool> { Some(c?) })().unwrap_or(false)),
            parse_quote!({
                let _f = async {
                    g().await;
                    return 1;
                };
                true
            }),
            parse_quote!(|| {
                yield 1;
            }),
            parse_quote!('a: {
                if c {
                    break 'a true;
                }
                false
            }),
            parse_quote!({
                let mut n = 0;
                'outer: while n < 3 {
                    n += 1;
                    loop {
                        if n == 2 {
                            continue 'outer;
                        }
                        break;
                    }
                    if n == 3 {
                        break;
                    }
                }
                true
            }),
            parse_quote!({
                for x in v {
                    if x {
                        break;
                    }
                }
                true
            }),
            parse_quote!({
                fn helper(x: Option<u8>) -> Option<u8> {
                    Some(x? + 1)
                }
                helper(c).is_some()
            }),
            parse_quote!(kani::forall!(|i in (0, n)| { if i == 0 { return true; } i < n })),
            parse_quote!(matches!(c, Some(x) if x > 0)),
            parse_quote!(matches!(c, Some(_) if loop { break true; })),
            parse_quote!(format!("{:?}", x).len() > 0),
            // `?Sized` in the tokens of a macro is a bound.
            parse_quote!(is_sized!(T: ?Sized)),
        ];
        for expr in cases {
            assert_eq!(
                errors("requires", expr.clone(), &no_lifted_calls),
                0,
                "{}",
                quote::quote!(#expr)
            );
        }
        // The closure of a postcondition has its own control flow.
        let ensures = parse_quote!(|r| {
            if *r {
                return true;
            }
            old(x) == 0
        });
        assert_eq!(errors("ensures", ensures, &is_old_call), 0);
    }
}
