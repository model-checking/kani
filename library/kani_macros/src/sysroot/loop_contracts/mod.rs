// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Implementation of the loop contracts code generation.
//!

use crate::sysroot::early_exit::{early_exit_error, early_exit_error_in_closure_body};
use proc_macro::TokenStream;
use proc_macro2_diagnostics::{Diagnostic, Level};
use quote::{format_ident, quote, quote_spanned};
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::token::AndAnd;
use syn::{
    BinOp, Block, Expr, ExprBinary, ExprForLoop, ExprLoop, ExprWhile, Ident, Stmt, Token,
    parse_macro_input, parse_quote, visit_mut::VisitMut,
};

/*
    Transform the loop to support on_entry(expr) : the value of expr before entering the loop
    1. For each on_entry(expr) in the loop variant, replace it with a newly generated "memory" variable old_k
    2. Add the declaration of i before the loop: let old_k = expr
    For example:
    #[kani::loop_invariant(on_entry(x+y) = x + y -1)]
    while(....)

    is transformed into
    let old_1 = x + y
    #[kani::loop_invariant(old_1 = x + y -1)]
    while(....)

    Then the loop_invartiant is transformed.

    Transform the loop to support prev(expr) : the value of expr at the end of the previous iteration
    Semantic: If the loop has at least 1 iteration: prev(expr) is the value of expr at the end of the previous iteration. Otherwise, just remove the loop (without check for the invariant too).

    Transformation: basically, if the loop has at least 1 iteration (loop_quard is satisfied at the beginning), we unfold the loop once, declare the variables for prev values and update them at the beginning of the loop body.
    Otherwise, we remove the loop.
    If there is a prev(expr) in the loop_invariant:
    1. Firstly, add an if block whose condition is the loop_quard, inside its body add/do the followings:
    2. For each prev(expr) in the loop variant, replace it with a newly generated "memory" variable prev_k
    3. Add the declaration of prev_k before the loop: let mut prev_k = expr
    4. Define a mut closure whose body is exactly the loop body, but replace all continue/break statements with return true/false statements,
            then add a final return true statement at the end of it
    5. Add an if statement with condition to be the that closure's call (the same as run the loop once):
        True block: add the loop with expanded macros (see next section) and inside the loop body:
            add the assignment statements (exactly the same as the declarations without the "let mut") on the top to update the "memory" variables
        Else block: Add the assertion for the loop_invariant (not includes the loop_quard): check if the loop_invariant holds after the first iteration.

    For example:
    #[kani::loop_invariant(prev(x+y) = x + y -1 && ...)]
    while(loop_guard)
    {
        loop_body
    }

    is transformed into

    assert!(loop_guard);
    let mut prev_1 = x + y;
    let mut loop_body_closure = || {
        loop_body_replaced //replace breaks/continues in loop_body with returns
    };
    if loop_body_closure(){
        #[kani::loop_invariant(prev_1  = x + y -1)]
        while(loop_guard)
        {
            prev_1 = x + y;
            loop_body
        }
    }
    else{
        assert!(prev_1 = x + y -1 && ...);
    }

    Finally, expand the loop contract macro.

    A while loop of the form
    ``` rust
     while guard {
         body
     }
    ```
    will be annotated as
    ``` rust
    #[inline(never)]
    #[kanitool::fn_marker = "kani_register_loop_contract"]
    const fn kani_register_loop_contract_id<T, F: FnOnce() -> T>(f: F) -> T {
        unreachable!()
    }
     while kani_register_loop_contract_id(|| -> bool {inv};) && guard {
         body
     }
    ```
*/

/// Evaluate `expr` as a clause: between `enter_contract_clause()` and `exit_contract_clause()`,
/// with the clause effect check at the end, which returns the value (see `clause_effects_check`
/// in `kani_core`).
///
/// Unlike the clauses of function contracts, a loop contract expression is evaluated in the body
/// of the enclosing function, often inside the body of an outer loop, so it uses no guard: a
/// value with drop glue in the body of a loop with a contract makes the loop contract
/// instrumentation of CBMC very costly. Instead of the guard, `ClauseEffectPass` rejects an early
/// exit from the bracket in MIR, which also sees the exits that macros produce.
fn bracket_clause(expr: proc_macro2::TokenStream) -> proc_macro2::TokenStream {
    // Mixed-site hygiene: the expression cannot name the local (see `clause_local` in the
    // contract macros).
    let value = proc_macro2::Ident::new("__kani_clause_value", proc_macro2::Span::mixed_site());
    quote!({
        kani::internal::enter_contract_clause();
        let #value = #expr;
        let #value = kani::internal::clause_effects_check(#value);
        kani::internal::exit_contract_clause();
        #value
    })
}

/// A statement that type-checks `expr` as the body of an `Fn` closure, in a branch that never
/// runs, so that the borrow checker rejects a move out of a variable of the program, which would
/// remove the drop of the value at the end of its scope (e.g. `on_entry({ mem::forget(d); 0 })`).
/// The expressions of loop contracts are evaluated in the enclosing function, where such a move
/// compiles, and optimized MIR may not show it. The closures of function contracts already have
/// this property.
///
/// In a closure, a `break` or `continue` that a macro hides also fails to compile, since it cannot
/// leave the closure.
fn reject_moves(expr: proc_macro2::TokenStream) -> Stmt {
    parse_quote!(
        if false {
            let _: &dyn Fn() = &|| {
                let _ = #expr;
            };
        }
    )
}

/// The same as [`reject_moves`] for the targets of `loop_modifies`, in an `FnMut` closure, since a
/// target may borrow a variable mutably, e.g. `a.as_mut_ptr()`. The caller borrows each target, so
/// that a target that is a variable is not moved.
fn reject_moves_mut(expr: proc_macro2::TokenStream) -> Stmt {
    parse_quote!(
        if false {
            let _: &mut dyn FnMut() = &mut || {
                let _ = #expr;
            };
        }
    )
}

/// Evaluate the `let` statement `binding` as a clause, keeping the binding in the enclosing scope,
/// where the loop contract uses the value that it saves (the variables of `on_entry` and `prev`).
/// The initializer of `binding` must not extend the lifetime of a temporary, which would then be
/// dropped after the evaluation.
fn bracket_clause_binding(binding: Stmt) -> Vec<Stmt> {
    parse_quote!(
        kani::internal::enter_contract_clause();
        #binding
        kani::internal::clause_effects_check(());
        kani::internal::exit_contract_clause();
    )
}

struct TransformationResult {
    transformed_expr: Expr,
    declarations_block: Block,
    assignments_block: Block,
}

struct CallReplacer {
    old_name: String,
    replacements: Vec<(Expr, proc_macro2::Ident)>,
    counter: usize,
    var_prefix: String,
}

// This impl replaces any function call of a function name : old_name with a newly generated variable.
impl CallReplacer {
    fn new(old_name: &str, var_prefix: String) -> Self {
        Self { old_name: old_name.to_string(), replacements: Vec::new(), counter: 0, var_prefix }
    }

    fn generate_var_name(&mut self) -> proc_macro2::Ident {
        let var_name = format_ident!("{}_{}", self.var_prefix, self.counter);
        self.counter += 1;
        var_name
    }

    //Check if the function name is old_name
    fn should_replace(&self, expr_path: &syn::ExprPath) -> bool {
        let full_path = expr_path
            .path
            .segments
            .iter()
            .map(|seg| seg.ident.to_string())
            .collect::<Vec<_>>()
            .join("::");

        full_path == self.old_name
    }
}

impl VisitMut for CallReplacer {
    fn visit_expr_mut(&mut self, expr: &mut Expr) {
        // Visit nested expressions first
        syn::visit_mut::visit_expr_mut(self, expr);

        if let Expr::Call(call) = expr
            && let Expr::Path(expr_path) = &*call.func
            && self.should_replace(expr_path)
        {
            let replace_var = self.replacements.iter().find(|(e, _)| e == expr).map(|(_, v)| v);
            if let Some(var) = replace_var {
                *expr = syn::parse_quote!(#var);
            } else {
                let new_var = self.generate_var_name();
                self.replacements.push((expr.clone(), new_var.clone()));
                *expr = syn::parse_quote!(#new_var);
            };
        }
    }
}

// The main function to replace the function call with the variables
fn transform_function_calls(
    expr: Expr,
    function_name: &str,
    var_prefix: String,
) -> TransformationResult {
    let mut replacer = CallReplacer::new(function_name, var_prefix);
    let mut transformed_expr = expr;
    replacer.visit_expr_mut(&mut transformed_expr);

    let mut newreplace: Vec<(Expr, Ident)> = Vec::new();
    for (call, var) in replacer.replacements {
        if let Expr::Call(call_expr) = call {
            let insideexpr = call_expr.args[0].clone();
            newreplace.push((insideexpr, var.clone()));
        }
    }

    // Generate declarations block of the newly generated variables (will added before the loop)
    // The saved values are clause evaluations. Each declaration keeps the shape that the loop
    // contract pass of the compiler moves to the loop head (see
    // `move_storagelive_assign_to_loophead`).
    let declarations: Vec<Stmt> = newreplace
        .iter()
        .flat_map(|(call, var)| {
            // The receiver is parenthesized, as in the move check: `on_entry(&n)` saves `(&n).clone()`
            // and not `&n.clone()`, whose clone the `let` would keep alive after the evaluation.
            std::iter::once(reject_moves(quote!((#call).clone())))
                .chain(bracket_clause_binding(parse_quote!(let mut #var = (#call).clone();)))
        })
        .collect();
    let declarations_block: Block = syn::parse_quote!({
        #(#declarations)*
    });

    // Generate declarations block of the newly generated variables (will be added on the loop of the loop body)
    let assignments: Vec<Stmt> = newreplace
        .into_iter()
        .map(|(call, var)| {
            let value = bracket_clause(quote!((#call).clone()));
            syn::parse_quote!(#var = #value;)
        })
        .collect();
    let assignments_block: Block = syn::parse_quote!({
        #(#assignments)*
    });

    TransformationResult { transformed_expr, declarations_block, assignments_block }
}

/// Rewrites the body of the loop that has `prev` into the body of a closure that runs one
/// iteration (see the comment at the top of this file): a `break` or `continue` of that loop
/// becomes a `return` from the closure, saying whether the loop goes on, and a `return` from the
/// enclosing function becomes a `return` that carries its value out of the closure.
///
/// Only jumps that leave the loop body are rewritten. A `break` or `continue` that targets a loop
/// nested in the body (unlabeled inside that loop, or naming its label), or a `break` out of a
/// labeled block in the body, stays as it is, as does everything inside a nested closure or `async`
/// block, whose `return`s belong to that closure.
/// Rewriting those made, e.g., an unlabeled `break` of an inner loop end the outer loop after its
/// first iteration, so the rest of the outer loop was never checked.
struct BreakContinueReplacer {
    /// The label of the loop whose body is being rewritten, if it has one.
    loop_label: Option<syn::Lifetime>,
    /// The loops and labeled blocks between the loop body and the expression being visited,
    /// innermost last.
    nested: Vec<JumpTarget>,
    /// A `break` or `continue` that targets a loop enclosing the rewritten one. The closure that
    /// runs the first iteration cannot express it, so it is reported as unsupported.
    enclosing_jump: Option<proc_macro2::Span>,
}

/// Something nested in the loop body that a `break` or `continue` can target.
enum JumpTarget {
    /// A loop, with its label if it has one.
    Loop(Option<syn::Lifetime>),
    /// A labeled block (`'a: { .. }`), which only a `break` naming it can target.
    Block(syn::Lifetime),
}

impl JumpTarget {
    fn label(&self) -> Option<&syn::Lifetime> {
        match self {
            JumpTarget::Loop(label) => label.as_ref(),
            JumpTarget::Block(label) => Some(label),
        }
    }
}

impl BreakContinueReplacer {
    /// Whether a `break`/`continue` with the given label leaves the loop body, i.e. targets the
    /// loop that is being rewritten rather than something nested in its body.
    fn targets_rewritten_loop(&self, label: &Option<syn::Lifetime>) -> bool {
        match label {
            // An unlabeled jump targets the innermost loop; a block is never its target.
            None => !self.nested.iter().any(|target| matches!(target, JumpTarget::Loop(_))),
            // A labeled jump targets the innermost loop or block with that label, so a nested one
            // that reuses the rewritten loop's label takes precedence over it.
            Some(label) => !self.targets_nested(label) && self.loop_label.as_ref() == Some(label),
        }
    }

    fn targets_nested(&self, label: &syn::Lifetime) -> bool {
        self.nested.iter().any(|target| target.label() == Some(label))
    }

    /// Record a labeled jump that targets neither the rewritten loop nor one nested in it.
    fn check_enclosing_jump(&mut self, label: &Option<syn::Lifetime>, span: proc_macro2::Span) {
        if let Some(name) = label
            && !self.targets_nested(name)
            && self.loop_label.as_ref() != Some(name)
            && self.enclosing_jump.is_none()
        {
            self.enclosing_jump = Some(span);
        }
    }

    fn visit_nested(&mut self, target: JumpTarget, expr: &mut Expr) {
        self.nested.push(target);
        syn::visit_mut::visit_expr_mut(self, expr);
        self.nested.pop();
    }
}

impl VisitMut for BreakContinueReplacer {
    fn visit_expr_mut(&mut self, expr: &mut Expr) {
        match expr {
            // A nested closure or `async` block has its own `return`s, and cannot `break` or
            // `continue` an enclosing loop.
            Expr::Closure(_) | Expr::Async(_) => return,
            Expr::ForLoop(e) => {
                let label = e.label.as_ref().map(|l| l.name.clone());
                return self.visit_nested(JumpTarget::Loop(label), expr);
            }
            Expr::Loop(e) => {
                let label = e.label.as_ref().map(|l| l.name.clone());
                return self.visit_nested(JumpTarget::Loop(label), expr);
            }
            Expr::While(e) => {
                let label = e.label.as_ref().map(|l| l.name.clone());
                return self.visit_nested(JumpTarget::Loop(label), expr);
            }
            Expr::Block(syn::ExprBlock { label: Some(label), .. }) => {
                let label = label.name.clone();
                return self.visit_nested(JumpTarget::Block(label), expr);
            }
            _ => {}
        }

        // Visit nested expressions first
        syn::visit_mut::visit_expr_mut(self, expr);

        match expr {
            Expr::Break(b) => self.check_enclosing_jump(&b.label, b.span()),
            Expr::Continue(c) => self.check_enclosing_jump(&c.label, c.span()),
            _ => {}
        }

        // Replace the expression
        *expr = match expr {
            Expr::Break(b) if self.targets_rewritten_loop(&b.label) => {
                syn::parse_quote!(return (false, None))
            }
            Expr::Continue(c) if self.targets_rewritten_loop(&c.label) => {
                syn::parse_quote!(return (true, None))
            }
            Expr::Return(rexpr) => match rexpr.expr.clone() {
                Some(ret) => syn::parse_quote!(return (false, Some(#ret))),
                _ => syn::parse_quote!(return (false, Some(()))),
            },
            _ => return,
        };
    }

    // An item (e.g. a nested `fn`) has its own `return`s and loops.
    fn visit_item_mut(&mut self, _item: &mut syn::Item) {}
}

// This function replace the break/continue statements inside a loop body with return statements
fn transform_break_continue(
    block: &mut Block,
    loop_label: Option<syn::Lifetime>,
) -> Option<proc_macro2::Span> {
    let mut replacer =
        BreakContinueReplacer { loop_label, nested: Vec::new(), enclosing_jump: None };
    replacer.visit_block_mut(block);
    let return_stmt: Stmt = syn::parse_quote! {
        return (true, None);
    };
    // Add semicolon to the last statement if it's an expression without semicolon
    if let Some(&mut Stmt::Expr(_, ref mut semi)) = block.stmts.last_mut()
        && semi.is_none()
    {
        *semi = Some(Default::default());
    }
    block.stmts.push(return_stmt);
    replacer.enclosing_jump
}

fn while_let_rewrite(loopexpr: Stmt) -> Stmt {
    if let Stmt::Expr(ref expr, _) = loopexpr
        && let Expr::While(ExprWhile { attrs, label, cond, body, .. }) = expr
        && let Expr::Let(ref let_expr) = **cond
    {
        let pat = &let_expr.pat;
        let scrutinee = &let_expr.expr;

        // Transform to loop with match.
        // Keep the label and the remaining attributes of the loop (e.g., a
        // `#[kani::loop_decreases]` written after `#[kani::loop_invariant]`).
        return parse_quote! {
            #(#attrs)*
            #label loop {
                match #scrutinee {
                    #pat => #body,
                    _ => break,
                }
            };
        };
    }

    if let Some(rewritten) = while_let_chain_rewrite(&loopexpr) {
        return rewritten;
    }

    loopexpr.clone()
}

/// Rewrite a `while` loop whose condition is a let chain
/// (`c1 && let p = e && ...`) into an equivalent `loop`, so the invariant
/// machinery (which rebuilds `while` conditions and cannot re-emit a `let`
/// inside the rebuilt condition; see issue #4943) only ever sees a plain
/// `loop`.
///
/// `while c1 && let Some(x) = e { body }` becomes:
/// ```ignore
/// loop {
///     if c1 && let Some(x) = e { body } else { break }
/// }
/// ```
/// Evaluation order and short-circuiting match the original chain; `break`
/// and `continue` in the body keep their targets (an `if` is not a loop).
/// The loop's label and attributes are preserved on the new `loop`.
fn while_let_chain_rewrite(loopexpr: &Stmt) -> Option<Stmt> {
    let Stmt::Expr(Expr::While(ew), _) = loopexpr else {
        return None;
    };
    let mut operands: Vec<Expr> = Vec::new();
    collect_and_chain_operands(&ew.cond, &mut operands);
    // A chain has at least two operands with a `let` among them; a bare
    // `while let` was already handled by the arm above.
    if operands.len() < 2 || !operands.iter().any(|e| matches!(e, Expr::Let(_))) {
        return None;
    }
    let cond = &ew.cond;
    let body = &ew.body;
    let new_loop = ExprLoop {
        attrs: ew.attrs.clone(),
        label: ew.label.clone(),
        loop_token: Default::default(),
        body: parse_quote! {{
            if #cond #body else {
                break;
            }
        }},
    };
    Some(Stmt::Expr(Expr::Loop(new_loop), Some(Default::default())))
}

/// Flatten the left-associated top-level `&&` operands of a condition,
/// in evaluation order. `a && b && c` yields `[a, b, c]`.
fn collect_and_chain_operands(cond: &Expr, out: &mut Vec<Expr>) {
    if let Expr::Binary(bin) = cond
        && matches!(bin.op, BinOp::And(_))
    {
        collect_and_chain_operands(&bin.left, out);
        out.push((*bin.right).clone());
    } else {
        out.push(cond.clone());
    }
}

/*
`for` loop implementation:
A for loop of the form
``` rust
for pat in expr {
    body
}
```
is transformed into a `while` loop:

``` rust
let kaniiter = kani::KaniIntoIter::kani_into_iter(expr); \\ init_iter_stmt
let kani_iter_len = kani::KaniIter::len(&kaniiter); \\ init_len_stmt
if kani_iter_len > 0 {
    let mut kani_index = 0; \\ init_index_stmt
    kani::assume (kani::KaniIter::assumption(&kaniiter)); \\ iter_assume_stmt
    let pat = kani::KaniIter::first(&kaniiter); \\ init_pat_stmt
    while kani_index < kani_iter_len {
        kani::assume (kani::KaniIter::assumption(&kaniiter)); \\ iter_assume_stmt
        let pat = kani::KaniIter::nth(&kaniiter, kani_index); \\ pat_assign_stmt
        kani_index = kani_index + 1; \\ increase_iter_stmt
        body
    }
}
```
Note that

1. expr's type is required to impl KaniIntoIter trait, which is the override impl of Rust's IntoIter (see library/kani_core/src/iter.rs).
Reasons:
    a) Avoid types that cannot be havocked effectively (user cannot state the type invariant in the loop invariant due to private fields)
    b) There is no generic way to handle Rust's into_iter().

2. The init_index_stmt and init_pat_stmt statements supports writing the loop-invariant properties that involve pat and kani_index

3. The iter_assume_stmt assumes some truths about allocation, so that the user does not neet to specify them in the loop invariant
*/

//The group of 5 extra stmts (mentioned above) that are outside of the loop
pub struct ForLoopExtraStmts {
    init_iter_stmt: Stmt,
    init_len_stmt: Stmt,
    init_index_stmt: Stmt,
    init_pat_stmt: Stmt,
    iter_assume_stmt: Stmt,
    kani_index: Ident,
    kani_iter_len: Ident,
}

//Transform a for loop into a while loop according to the mechanism mentioned above
pub fn transform_for_to_loop(
    for_loop: ExprForLoop,
    loop_id: &str,
) -> (Stmt, Option<ForLoopExtraStmts>) {
    // Extract components from the for loop
    let attrs = for_loop.attrs;
    let label = for_loop.label;
    let pat = *for_loop.pat;
    let expr = for_loop.expr;
    let body = for_loop.body;

    // Create an iterator variable name
    let mut index_name = "kani_index".to_owned();
    index_name.push_str(loop_id);
    let kani_index = format_ident!("{}", index_name);

    let mut iter_name = "kaniiter".to_owned();
    iter_name.push_str(loop_id);
    let iter_ident = format_ident!("{}", iter_name);

    let mut len_name = "kani_iter_len".to_owned();
    len_name.push_str(loop_id);
    let kani_iter_len = format_ident!("{}", len_name);

    // Create initialization statement for the iterator
    let init_iter_stmt: Stmt = parse_quote! {
        let #iter_ident = kani::KaniIntoIter::kani_into_iter(#expr);
    };

    let init_index_stmt: Stmt = parse_quote! {
        let mut #kani_index = 0;
    };

    let init_len_stmt: Stmt = parse_quote! {
        let #kani_iter_len = kani::KaniIter::len(&#iter_ident);
    };

    // It is very hard to handle "let mut" for tuples
    // We instead use the shadowed "pat" ident in pat_assign_stmt
    // Let's call the "pat" ident here the "firstpat" and the one in pat_assign_stmt the "indexpat"
    // We will replace the "firstpat" with the "indexpat" (and all their projections)
    // by the function replace_firstpat_by_indexingpat in kani_middle/transform/loop_contracts.rs
    let init_pat_stmt: Stmt = parse_quote! {
        let #pat = kani::KaniIter::first(&#iter_ident);
    };

    // Create the new loop body with iterator advancement
    let mut new_body_stmts = Vec::new();

    let iter_assume_stmt: Stmt = parse_quote! {
        kani::assume (kani::KaniIter::assumption(&#iter_ident));
    };

    // Increase the iter
    let increase_iter_stmt: Stmt = parse_quote! {
        #kani_index = #kani_index + 1;
    };

    let pat_assign_stmt: Stmt = parse_quote! {
        // See the comments in init_pat_stmt
        let #pat = kani::KaniIter::nth(&#iter_ident, #kani_index);
    };

    new_body_stmts.push(iter_assume_stmt.clone());
    new_body_stmts.push(pat_assign_stmt);
    new_body_stmts.push(increase_iter_stmt);

    // Add the original loop body statements
    new_body_stmts.extend(body.stmts.iter().cloned());

    // Create the final expression with the iterator initialization.
    // Keep the label and the remaining attributes of the loop (e.g., a `#[kani::loop_decreases]`
    // written after `#[kani::loop_invariant]`).
    let loop_loop: Stmt = parse_quote! {
            #(#attrs)*
            #label while (#kani_index < #kani_iter_len) {
                #(#new_body_stmts)*
            }
    };
    let for_loop_extras = ForLoopExtraStmts {
        init_iter_stmt,
        init_len_stmt,
        init_index_stmt,
        init_pat_stmt,
        iter_assume_stmt,
        kani_index,
        kani_iter_len,
    };

    (loop_loop, Some(for_loop_extras))
}

struct KaniIndexReplacer {
    pub kani_index: Ident,
}

impl VisitMut for KaniIndexReplacer {
    fn visit_expr_mut(&mut self, expr: &mut Expr) {
        // Check if this is a path expression like "kani::index"
        let kani_index = self.kani_index.clone();
        if let Expr::Path(expr_path) = expr
            && expr_path.path.segments.len() == 2
        {
            let first = &expr_path.path.segments[0].ident;
            let second = &expr_path.path.segments[1].ident;

            if first == "kani" && second == "index" {
                // Replace with single identifier "kani_index"
                *expr = syn::parse_quote!(#kani_index);
                return;
            }
        }
        // Handle macro expressions
        if let Expr::Macro(expr_macro) = expr {
            let tokens_str = expr_macro.mac.tokens.to_string();
            let replaced = tokens_str.replace("kani::index", &self.kani_index.to_string());

            if let Ok(new_tokens) = replaced.parse() {
                expr_macro.mac.tokens = new_tokens;
            }
        }

        // Continue visiting nested expressions
        syn::visit_mut::visit_expr_mut(self, expr);
    }
}

struct KaniIterLenReplacer {
    pub kani_iter_len: Ident,
}

impl VisitMut for KaniIterLenReplacer {
    fn visit_expr_mut(&mut self, expr: &mut Expr) {
        // Check if this is a path expression like "kani::index"
        let kani_iter_len = self.kani_iter_len.clone();
        if let Expr::Path(expr_path) = expr
            && expr_path.path.segments.len() == 2
        {
            let first = &expr_path.path.segments[0].ident;
            let second = &expr_path.path.segments[1].ident;

            if first == "kani" && second == "iter_len" {
                // Replace with single identifier "kani_index"
                *expr = syn::parse_quote!(#kani_iter_len);
                return;
            }
        }

        // Handle macro expressions
        if let Expr::Macro(expr_macro) = expr {
            let tokens_str = expr_macro.mac.tokens.to_string();
            let replaced = tokens_str.replace("kani::iter_len", &self.kani_iter_len.to_string());

            if let Ok(new_tokens) = replaced.parse() {
                expr_macro.mac.tokens = new_tokens;
            }
        }
        // Continue visiting nested expressions
        syn::visit_mut::visit_expr_mut(self, expr);
    }
}

/// Whether `attr` is a `#[kani::loop_invariant]` attribute, also written with another path that
/// ends in `loop_invariant` (e.g. a re-export, such as `kani_core::loop_invariant`).
fn is_loop_invariant_attr(attr: &syn::Attribute) -> bool {
    attr.path().segments.last().is_some_and(|seg| seg.ident == "loop_invariant")
}

/// Whether `attr` is a `#[kani::loop_modifies]` attribute, also written with another path that
/// ends in `loop_modifies`, or the attribute that `loop_modifies` leaves on its loop for
/// `#[kani::loop_invariant]` (`#[kanitool::loop_modifies]`).
fn is_loop_modifies_attr(attr: &syn::Attribute) -> bool {
    attr.path().segments.last().is_some_and(|seg| seg.ident == "loop_modifies")
}

/// The attributes of `loop_stmt`, if it is a loop or call-site combinator statement.
fn loop_attrs_mut(loop_stmt: &mut Stmt) -> Option<&mut Vec<syn::Attribute>> {
    match loop_stmt {
        Stmt::Expr(Expr::While(ExprWhile { attrs, .. }), _)
        | Stmt::Expr(Expr::ForLoop(ExprForLoop { attrs, .. }), _)
        | Stmt::Expr(Expr::Loop(syn::ExprLoop { attrs, .. }), _)
        | Stmt::Expr(Expr::Call(syn::ExprCall { attrs, .. }), _)
        | Stmt::Expr(Expr::MethodCall(syn::ExprMethodCall { attrs, .. }), _)
        | Stmt::Local(syn::Local { attrs, .. }) => Some(attrs),
        _ => None,
    }
}

/// Remove the other `#[kani::loop_invariant]` attributes of the loop, and return their
/// invariants. The invariant of a loop with several `#[kani::loop_invariant]` attributes is the
/// conjunction of their invariants.
fn take_other_loop_invariants(loop_stmt: &mut Stmt) -> syn::Result<Vec<Expr>> {
    let Some(attrs) = loop_attrs_mut(loop_stmt) else { return Ok(Vec::new()) };
    let (invariant_attrs, other_attrs): (Vec<_>, Vec<_>) =
        std::mem::take(attrs).into_iter().partition(is_loop_invariant_attr);
    *attrs = other_attrs;
    invariant_attrs.iter().map(|attr| attr.parse_args::<Expr>()).collect()
}

/// Remove the `#[kani::loop_modifies]` attributes of the loop, and return their targets, or
/// `None` if the loop has none. The loop modifies clause of a loop with several
/// `#[kani::loop_modifies]` attributes has the targets of all of them.
fn take_loop_modifies(loop_stmt: &mut Stmt) -> syn::Result<Option<Vec<Expr>>> {
    let Some(attrs) = loop_attrs_mut(loop_stmt) else { return Ok(None) };
    let (modifies_attrs, other_attrs): (Vec<_>, Vec<_>) =
        std::mem::take(attrs).into_iter().partition(is_loop_modifies_attr);
    *attrs = other_attrs;
    if modifies_attrs.is_empty() {
        return Ok(None);
    }
    let mut targets = Vec::new();
    for attr in modifies_attrs {
        match &attr.meta {
            // `#[kani::loop_modifies]` without parentheses is an empty clause.
            syn::Meta::Path(_) => {}
            syn::Meta::List(_) => targets
                .extend(attr.parse_args_with(Punctuated::<Expr, Token![,]>::parse_terminated)?),
            syn::Meta::NameValue(_) => {
                return Err(syn::Error::new_spanned(
                    attr,
                    "expected `#[kani::loop_modifies(target1, target2, ...)]`",
                ));
            }
        }
    }
    Ok(Some(targets))
}

/// The statements that bind the targets of the loop modifies clause of a loop to
/// `kani_loop_modifies`. `#[kani::loop_invariant]` puts them right before the loop, where the
/// loop contract pass of the compiler finds them.
///
/// The targets are evaluated as a clause. The binding is assigned, not initialized: an
/// assignment does not extend the lifetime of a temporary, so a temporary that a target creates
/// is dropped in the evaluation, where its destructor is checked. A target that borrows such a
/// temporary (e.g. `&Noisy`) would dangle during the loop: the use of the binding after the
/// assignment makes the borrow checker reject it (E0716).
///
/// The bindings have mixed-site hygiene, so they don't shadow a variable of the program with the
/// same name: a target, the loop body and the code after the loop still see the program's
/// variable. The compiler finds the bindings by their names in the debug info, which hygiene
/// doesn't change.
fn loop_modifies_binding(targets: &[Expr]) -> Vec<Stmt> {
    let mixed_site = proc_macro2::Span::mixed_site();
    let loop_assign_ident = proc_macro2::Ident::new("kani_loop_modifies", mixed_site);
    if targets.is_empty() {
        // An empty clause: the loop modifies nothing outside of it. Bind a reference to a local
        // of zero size, which codegen does not use as a target, rather than `()`, which MIR
        // optimizations remove, so that codegen still sees that the loop has a clause.
        let empty = proc_macro2::Ident::new("__kani_empty_loop_clause", mixed_site);
        parse_quote! {
            let #empty = ();
            let #loop_assign_ident = &#empty;
        }
    } else {
        // A tuple, even for a single target: MIR optimizations merge a binding to a variable
        // (e.g. `#[kani::loop_modifies(p)]` with a pointer `p`) with that variable.
        // The check borrows each target: a target that is a variable, such as a `&mut`
        // reference, is moved into the binding, which a closure cannot do with a capture.
        let reject_moves_stmt = reject_moves_mut(quote!((#(&(#targets),)*)));
        parse_quote! {
            #reject_moves_stmt
            kani::internal::enter_contract_clause();
            let #loop_assign_ident;
            #loop_assign_ident = (#(#targets,)*);
            let _ = &#loop_assign_ident;
            kani::internal::clause_effects_check(());
            kani::internal::exit_contract_clause();
        }
    }
}

fn is_callee_loop_expr(expr: &Expr) -> bool {
    matches!(expr, Expr::Call(_) | Expr::MethodCall(_))
}

fn is_callee_loop_stmt(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Expr(expr, _) => is_callee_loop_expr(expr),
        Stmt::Local(local) => local.init.as_ref().is_some_and(|i| is_callee_loop_expr(&i.expr)),
        _ => false,
    }
}

// An attributed match-arm loop can include its trailing comma.
// Also accepts call/method-call statements and `let pat = call();` bindings for
// call-site loop contracts on combinator calls (`kani#4893`).
struct LoopInput(Stmt);

impl syn::parse::Parse for LoopInput {
    fn parse(input: syn::parse::ParseStream<'_>) -> syn::Result<Self> {
        let fork = input.fork();
        let attrs = fork.call(syn::Attribute::parse_outer).unwrap_or_default();
        if fork.peek(Token![let]) {
            let stmt: Stmt = input.parse()?;
            if let Stmt::Local(ref local) = stmt
                && local.init.as_ref().is_some_and(|init| is_callee_loop_expr(&init.expr))
            {
                return Ok(Self(stmt));
            }
            let _ = attrs;
            return Err(syn::Error::new_spanned(
                stmt,
                "loop contract attribute must be applied to a loop expression",
            ));
        }
        let expr: Expr = input.parse()?;
        if !matches!(
            expr,
            Expr::Loop(_) | Expr::While(_) | Expr::ForLoop(_) | Expr::Call(_) | Expr::MethodCall(_)
        ) {
            return Err(syn::Error::new_spanned(
                expr,
                "loop contract attribute must be applied to a loop expression",
            ));
        }
        let semi: Option<Token![;]> = input.parse()?;
        if semi.is_none() {
            let _: Option<Token![,]> = input.parse()?;
        }
        Ok(Self(Stmt::Expr(expr, semi)))
    }
}

/// Combine all call-site `loop_invariant` expressions into one closure predicate.
///
/// A single closure is kept as-is. Plain expressions are combined as before. When multiple
/// invariants include closures, each closure is called from a combined closure with the same
/// maximum arity so parameterized and plain invariants can be stacked together.
fn callee_invariant_closure(inv_expr: Expr, other_invariants: Vec<Expr>) -> syn::Result<Expr> {
    let mut invariants: Vec<Expr> = std::iter::once(inv_expr).chain(other_invariants).collect();
    let mut max_arity = 0usize;
    for expr in &mut invariants {
        if let Expr::Closure(closure) = expr {
            if closure.inputs.len() > 2 {
                return Err(syn::Error::new(
                    closure.span(),
                    "call-site `#[kani::loop_invariant]` closure accepts at most 2 parameters \
                     (`|acc|` or `|acc, iter|`)",
                ));
            }
            if matches!(closure.output, syn::ReturnType::Default) {
                closure.output = parse_quote!(-> bool);
            }
            max_arity = max_arity.max(closure.inputs.len());
        }
    }
    if invariants.iter().all(|expr| !matches!(expr, Expr::Closure(_))) {
        let mut combined = invariants.remove(0);
        for other in invariants {
            combined = parse_quote! { (#combined) && (#other) };
        }
        return Ok(parse_quote! {
            || -> bool {
                let __kani_invariant: bool = #combined;
                kani::internal::clause_effects_check(__kani_invariant)
            }
        });
    }
    if invariants.len() == 1 {
        let mut expr = invariants.remove(0);
        if let Expr::Closure(ref mut closure) = expr {
            let body = &closure.body;
            *closure.body = parse_quote!({
                let __kani_invariant: bool = #body;
                kani::internal::clause_effects_check(__kani_invariant)
            });
        }
        return Ok(expr);
    }

    let mut outer_inputs: Vec<syn::Pat> = Vec::with_capacity(max_arity);
    let mut arg_idents: Vec<Ident> = Vec::with_capacity(max_arity);
    for idx in 0..max_arity {
        let ident = format_ident!("__kani_callee_inv_arg{}", idx);
        let ty = invariants.iter().find_map(|expr| {
            let Expr::Closure(closure) = expr else { return None };
            let syn::Pat::Type(pat_type) = closure.inputs.iter().nth(idx)? else { return None };
            Some((*pat_type.ty).clone())
        });
        let base_pat: syn::Pat = syn::parse_quote!(#ident);
        let pat: syn::Pat = match ty {
            Some(ty) => syn::Pat::Type(syn::PatType {
                attrs: Vec::new(),
                pat: Box::new(base_pat),
                colon_token: Default::default(),
                ty: Box::new(ty),
            }),
            None => base_pat,
        };
        outer_inputs.push(pat);
        arg_idents.push(ident);
    }

    let mut combined: Option<Expr> = None;
    for expr in invariants {
        let predicate: Expr = match expr {
            Expr::Closure(closure) => {
                let args = &arg_idents[..closure.inputs.len()];
                parse_quote! { (#closure)(#(#args),*) }
            }
            other => other,
        };
        combined = Some(match combined {
            Some(prev) => parse_quote! { (#prev) && (#predicate) },
            None => predicate,
        });
    }
    let body = combined.expect("at least one invariant");
    Ok(parse_quote! {
        |#(#outer_inputs),*| -> bool {
            let __kani_invariant: bool = #body;
            kani::internal::clause_effects_check(__kani_invariant)
        }
    })
}

fn on_entry_param_error_in_closure(closure: &syn::ExprClosure) -> Option<Diagnostic> {
    use std::collections::HashSet;
    use syn::visit::{self, Visit};

    struct PatIdents(HashSet<String>);
    impl<'ast> Visit<'ast> for PatIdents {
        fn visit_pat_ident(&mut self, i: &'ast syn::PatIdent) {
            self.0.insert(i.ident.to_string());
            visit::visit_pat_ident(self, i);
        }
    }
    let mut params = PatIdents(HashSet::new());
    for pat in &closure.inputs {
        params.visit_pat(pat);
    }
    if params.0.is_empty() {
        return None;
    }

    struct IdentFinder<'a> {
        params: &'a HashSet<String>,
        found: Option<proc_macro2::Span>,
    }
    impl<'ast> Visit<'ast> for IdentFinder<'_> {
        fn visit_expr_path(&mut self, path: &'ast syn::ExprPath) {
            if self.found.is_none()
                && path.qself.is_none()
                && let Some(ident) = path.path.get_ident()
                && self.params.contains(&ident.to_string())
            {
                self.found = Some(ident.span());
            }
            visit::visit_expr_path(self, path);
        }
    }

    struct OnEntryFinder<'a> {
        params: &'a HashSet<String>,
        error_span: Option<proc_macro2::Span>,
    }
    impl<'ast> Visit<'ast> for OnEntryFinder<'_> {
        fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
            if self.error_span.is_none()
                && let Expr::Path(path) = &*call.func
                && path.path.segments.last().is_some_and(|seg| seg.ident == "on_entry")
            {
                let mut finder = IdentFinder { params: self.params, found: None };
                for arg in &call.args {
                    finder.visit_expr(arg);
                }
                if let Some(span) = finder.found {
                    self.error_span = Some(span);
                    return;
                }
            }
            visit::visit_expr_call(self, call);
        }
    }

    let mut finder = OnEntryFinder { params: &params.0, error_span: None };
    finder.visit_expr(&closure.body);
    finder.error_span.map(|span| {
        Diagnostic::spanned(
            span,
            Level::Error,
            "`on_entry(...)` inside a call-site `#[kani::loop_invariant]` closure cannot \
             reference closure parameters",
        )
    })
}

fn expand_callee_loop_invariant(
    original_item: TokenStream,
    loop_stmt: Stmt,
    inv_expr: Expr,
    other_invariants: Vec<Expr>,
    modifies_targets: Option<Vec<Expr>>,
) -> TokenStream {
    let early_exit = std::iter::once(&inv_expr)
        .chain(&other_invariants)
        .find_map(|expr| match expr {
            Expr::Closure(closure) => {
                early_exit_error_in_closure_body(&closure.body, "loop_invariant")
            }
            _ => early_exit_error(expr, "loop_invariant"),
        })
        .or_else(|| {
            modifies_targets
                .iter()
                .flatten()
                .find_map(|target| early_exit_error(target, "loop_modifies"))
        });
    if let Some(early_exit) = early_exit {
        early_exit.emit();
        return original_item;
    }
    if let Some(diag) =
        std::iter::once(&inv_expr).chain(&other_invariants).find_map(|expr| match expr {
            Expr::Closure(closure) => on_entry_param_error_in_closure(closure),
            _ => None,
        })
    {
        return diag.emit_as_item_tokens().into();
    }

    let loop_id = generate_unique_id_from_span(&loop_stmt);
    let original_span = inv_expr.span();
    let call_span = match &loop_stmt {
        Stmt::Expr(Expr::Call(call), _) => call.span(),
        Stmt::Expr(Expr::MethodCall(call), _) => call.span(),
        Stmt::Local(local) => local.init.as_ref().map_or(original_span, |i| i.expr.span()),
        _ => original_span,
    };

    let inv_closure: Expr = match callee_invariant_closure(inv_expr, other_invariants) {
        Ok(expr) => expr,
        Err(err) => {
            return Diagnostic::spanned(err.span(), Level::Error, err.to_string())
                .emit_as_item_tokens()
                .into();
        }
    };

    let mut onentry_var_prefix: String = "__kani_onentry_var".to_owned();
    onentry_var_prefix.push_str(&loop_id);
    let replace_onentry = transform_function_calls(inv_closure, "on_entry", onentry_var_prefix);
    let inv_closure = replace_onentry.transformed_expr;
    let onentry_decl_stms = replace_onentry.declarations_block.stmts;

    let register_ident = format_ident!("kani_register_callee_loop_contract{}", loop_id);
    let boundary_ident = format_ident!("kani_callee_loop_call_boundary{}", loop_id);
    let inv_var = format_ident!("__kani_callee_loop_inv{}", loop_id);

    let (modifies_stmts, modifies_arg) = match modifies_targets {
        Some(targets) => {
            let mixed_site = proc_macro2::Span::mixed_site();
            let ident = proc_macro2::Ident::new("kani_callee_loop_modifies", mixed_site);
            let stmts: Vec<Stmt> = if targets.is_empty() {
                let empty = proc_macro2::Ident::new("__kani_empty_loop_clause", mixed_site);
                parse_quote! {
                    let #empty = ();
                    let #ident = &#empty;
                }
            } else {
                let reject_moves_stmt = reject_moves_mut(quote!((#(&(#targets),)*)));
                parse_quote! {
                    #reject_moves_stmt
                    kani::internal::enter_contract_clause();
                    let #ident;
                    #ident = (#(#targets,)*);
                    let _ = &#ident;
                    kani::internal::clause_effects_check(());
                    kani::internal::exit_contract_clause();
                }
            };
            (stmts, quote!(#ident))
        }
        None => (Vec::new(), quote!(())),
    };

    let wrap_call = |call_expr: &Expr| {
        // Give the marker call the annotated call expression's span so the compiler can
        // distinguish the outer annotated call from calls in its arguments.
        let marker_call = quote_spanned!(call_span =>
            let _ = #register_ident(&#inv_var, &#modifies_arg);
        );
        quote_spanned!(original_span =>
        {
            #(#onentry_decl_stms)*
            #[inline(never)]
            #[kanitool::fn_marker = "kani_register_callee_loop_contract"]
            const fn #register_ident<F, M>(_f: &F, _m: &M) -> bool {
                true
            }
            #[inline(never)]
            #[kanitool::fn_marker = "kani_callee_loop_call_boundary"]
            fn #boundary_ident<T>(value: T) -> T {
                value
            }
            let #inv_var = #inv_closure;
            #(#modifies_stmts)*
            #marker_call
            #boundary_ident(#call_expr)
        })
    };

    match loop_stmt {
        Stmt::Expr(call_expr, semi) => {
            let wrapped = wrap_call(&call_expr);
            quote_spanned!(original_span => #wrapped #semi).into()
        }
        Stmt::Local(mut local) => {
            let init = local.init.as_mut().expect("callee loop local must have initializer");
            let wrapped = wrap_call(&init.expr);
            *init.expr = syn::parse2(wrapped).expect("wrapped call expression");
            quote_spanned!(original_span => #local).into()
        }
        _ => unreachable!(),
    }
}

pub fn loop_invariant(attr: TokenStream, item: TokenStream) -> TokenStream {
    let original_item = item.clone();
    // parse the stmt of the loop
    let LoopInput(mut loop_stmt) = parse_macro_input!(item as LoopInput);
    // The invariants of the other `#[kani::loop_invariant]` attributes of the loop, if any.
    let other_invariants = match take_other_loop_invariants(&mut loop_stmt) {
        Ok(invariants) => invariants,
        Err(err) => return err.to_compile_error().into(),
    };
    let modifies_targets = match take_loop_modifies(&mut loop_stmt) {
        Ok(targets) => targets,
        Err(err) => return err.to_compile_error().into(),
    };
    if is_callee_loop_stmt(&loop_stmt) {
        let inv_expr: Expr = parse_macro_input!(attr as Expr);
        return expand_callee_loop_invariant(
            original_item,
            loop_stmt,
            inv_expr,
            other_invariants,
            modifies_targets,
        );
    }
    // The binding of the loop modifies clause of the loop, if any, which is put right before the
    // loop (after the code generated below for the loop, e.g. the `on_entry` variables or the
    // initialization of a `for` loop), so that it is attached to this loop.
    let modifies_stmts = modifies_targets.as_deref().map(loop_modifies_binding).unwrap_or_default();
    let modifies_targets = modifies_targets.unwrap_or_default();
    loop_stmt = while_let_rewrite(loop_stmt);
    let loop_id = generate_unique_id_from_span(&loop_stmt);
    //We use Option to mark if the loop is a for loop.
    //i.e. if for_loop_extras.is_some() then it is a for loop
    let mut for_loop_extras: Option<ForLoopExtraStmts> = None;
    if let Stmt::Expr(Expr::ForLoop(for_loop), _) = &loop_stmt {
        (loop_stmt, for_loop_extras) = transform_for_to_loop(for_loop.clone(), &loop_id);
    }
    // name of the loop invariant as closure of the form
    // __kani_loop_invariant_#startline_#startcol_#endline_#endcol
    let mut inv_name: String = "__kani_loop_invariant".to_owned();
    inv_name.push_str(&loop_id);

    // expr of the loop invariant
    let mut inv_expr: Expr = parse_macro_input!(attr as Expr);
    let original_span = inv_expr.span();
    // The invariants, with their `on_entry` and `prev` expressions, are evaluated in the
    // enclosing function, and so are the targets of the loop modifies clause.
    let early_exit = std::iter::once(&inv_expr)
        .chain(&other_invariants)
        .find_map(|expr| early_exit_error(expr, "loop_invariant"))
        .or_else(|| {
            modifies_targets.iter().find_map(|target| early_exit_error(target, "loop_modifies"))
        });
    if let Some(early_exit) = early_exit {
        early_exit.emit();
        return original_item;
    }
    for other_invariant in other_invariants {
        inv_expr = parse_quote! { (#inv_expr) && (#other_invariant) };
    }
    if let Some(ForLoopExtraStmts { ref kani_index, ref kani_iter_len, .. }) = for_loop_extras {
        let mut index_replacer = KaniIndexReplacer { kani_index: kani_index.clone() };
        index_replacer.visit_expr_mut(&mut inv_expr);
        let mut len_replacer = KaniIterLenReplacer { kani_iter_len: kani_iter_len.clone() };
        len_replacer.visit_expr_mut(&mut inv_expr);
        inv_expr = parse_quote! { #kani_index <= #kani_iter_len && #inv_expr};
    }

    // adding on_entry variables
    let mut onentry_var_prefix: String = "__kani_onentry_var".to_owned();
    onentry_var_prefix.push_str(&loop_id);
    let replace_onentry: TransformationResult =
        transform_function_calls(inv_expr.clone(), "on_entry", onentry_var_prefix);
    inv_expr = replace_onentry.transformed_expr.clone();
    let onentry_decl_stms = replace_onentry.declarations_block.stmts.clone();

    // adding prev variables
    let mut prev_var_prefix: String = "__kani_prev_var".to_owned();
    prev_var_prefix.push_str(&loop_id);
    let transform_inv: TransformationResult =
        transform_function_calls(inv_expr.clone(), "prev", prev_var_prefix);
    let has_prev = !transform_inv.declarations_block.stmts.is_empty();
    let prev_decl_stms = transform_inv.declarations_block.stmts.clone();
    let mut assign_stms = transform_inv.assignments_block.stmts.clone();
    let (mut loop_body, loop_guard, loop_label) = match loop_stmt {
        Stmt::Expr(ref mut e, _) => match e {
            Expr::While(ew) => {
                (ew.body.clone(), ew.cond.clone(), ew.label.as_ref().map(|l| l.name.clone()))
            }
            Expr::Loop(el) => {
                (el.body.clone(), parse_quote!(true), el.label.as_ref().map(|l| l.name.clone()))
            }
            _ => panic!(),
        },
        _ => panic!(),
    };
    let loop_body_stms = loop_body.stmts.clone();
    assign_stms.extend(loop_body_stms);
    let enclosing_jump = transform_break_continue(&mut loop_body, loop_label);
    if has_prev && let Some(span) = enclosing_jump {
        return Diagnostic::spanned(
            span,
            Level::Error,
            "`break` or `continue` to a loop enclosing a loop whose `#[kani::loop_invariant]` \
             uses `prev` is not supported"
                .to_string(),
        )
        .emit_as_item_tokens()
        .into();
    }
    let mut loop_body_closure_name: String = "__kani_loop_body_closure".to_owned();
    loop_body_closure_name.push_str(&loop_id);
    let loop_body_closure = format_ident!("{}", loop_body_closure_name);
    let mut loop_body_closure_ret_1_name: String = "__kani_loop_body_closure_ret_1".to_owned();
    loop_body_closure_ret_1_name.push_str(&loop_id);
    let loop_body_closure_ret_1 = format_ident!("{}", loop_body_closure_ret_1_name);
    let mut loop_body_closure_ret_2_name: String = "__kani_loop_body_closure_ret_2".to_owned();
    loop_body_closure_ret_2_name.push_str(&loop_id);
    let loop_body_closure_ret_2 = format_ident!("{}", loop_body_closure_ret_2_name);
    if has_prev {
        inv_expr = transform_inv.transformed_expr.clone();
        match loop_stmt {
            Stmt::Expr(ref mut e, _) => match e {
                Expr::While(ew) => ew.body.stmts = assign_stms.clone(),
                Expr::Loop(el) => el.body.stmts = assign_stms.clone(),
                _ => panic!(),
            },
            _ => panic!(),
        };
    }

    // The invariant that the first iteration of a loop with `prev` asserts when it leaves the
    // loop, evaluated as a clause.
    let inv_bracketed =
        bracket_clause(quote!({ let __kani_invariant: bool = #inv_expr; __kani_invariant }));

    // ident of the register function
    let mut register_name: String = "kani_register_loop_contract".to_owned();
    register_name.push_str(&loop_id);
    let register_ident = format_ident!("{}", register_name);

    match &mut loop_stmt {
        &mut Stmt::Expr(ref mut e, _) => match *e {
            Expr::While(ref mut ew) => {
                let new_cond: Expr = syn::parse(
                    quote_spanned!(original_span =>
                        #register_ident(&||->bool{
                            let __kani_invariant: bool = #inv_expr;
                            kani::internal::clause_effects_check(__kani_invariant)
                        }, 0))
                    .into(),
                )
                .unwrap();
                *(ew.cond) = Expr::Binary(ExprBinary {
                    attrs: Vec::new(),
                    left: Box::new(new_cond),
                    op: BinOp::And(AndAnd::default()),
                    right: ew.cond.clone(),
                });
            }
            Expr::Loop(ref mut el) => {
                let invstmt: Stmt = syn::parse(
                    quote_spanned!(original_span =>
                    if !(#register_ident(&||->bool{
                        let __kani_invariant: bool = #inv_expr;
                        kani::internal::clause_effects_check(__kani_invariant)
                    }, 0)) {assert!(false); unreachable!()};)
                    .into(),
                )
                .unwrap();
                let mut new_stmts: Vec<Stmt> = Vec::new();
                new_stmts.push(invstmt);
                new_stmts.extend(el.body.stmts.clone());
                el.body.stmts = new_stmts.clone();
            }
            _ => {
                return Diagnostic::spanned(
                    proc_macro2::Span::call_site(),
                    Level::Error,
                    "`#[kani::loop_invariant]` is now only supported for while-loops.".to_string(),
                )
                .note("for now, loop contracts is only supported for while-loops.".to_string())
                .emit_as_item_tokens()
                .into();
            }
        },
        _ => {
            return Diagnostic::spanned(
                proc_macro2::Span::call_site(),
                Level::Error,
                "`#[kani::loop_invariant]` is now only supported for while-loops.".to_string(),
            )
            .note("for now, loop contracts is only supported for while-loops.".to_string())
            .emit_as_item_tokens()
            .into();
        }
    }
    let ret: TokenStream = if let Some(ForLoopExtraStmts {
        init_iter_stmt,
        init_len_stmt,
        init_index_stmt,
        init_pat_stmt,
        iter_assume_stmt,
        kani_index: _,
        kani_iter_len,
    }) = for_loop_extras
    {
        if has_prev {
            quote_spanned!(original_span =>
            {
            #init_iter_stmt
            #init_len_stmt
            assert!(#kani_iter_len > 0, "undefined prev when iter's length is zero");
            {
            #init_index_stmt
            #iter_assume_stmt
            #init_pat_stmt
            #(#onentry_decl_stms)*
            #(#prev_decl_stms)*
            let mut #loop_body_closure = ||
            #loop_body;
            let (#loop_body_closure_ret_1, #loop_body_closure_ret_2) = #loop_body_closure ();
            if #loop_body_closure_ret_2.is_some() {
                return #loop_body_closure_ret_2.unwrap();
            }
            if #loop_body_closure_ret_1 {
            // Dummy function used to force the compiler to capture the environment.
            // We cannot call closures inside constant functions.
            // This function gets replaced by `kani::internal::call_closure`.
                #[inline(never)]
                #[kanitool::fn_marker = "kani_register_loop_contract"]
                const fn #register_ident<F: Fn() -> bool>(_f: &F, _transformed: usize) -> bool {
                    true
                }
                #(#modifies_stmts)*
                #loop_stmt
            }
            else {
                kani::panic_assert(
                    #inv_bracketed,
                    concat!("assertion failed: ", stringify!(#inv_expr)),
                );
            };
            }
            })
            .into()
        } else {
            quote_spanned!(original_span =>
            {
            #init_iter_stmt
            #init_len_stmt
            if #kani_iter_len > 0
            {
                #init_index_stmt
                #iter_assume_stmt
                #init_pat_stmt
                #(#onentry_decl_stms)*
                // Dummy function used to force the compiler to capture the environment.
                // We cannot call closures inside constant functions.
                // This function gets replaced by `kani::internal::call_closure`.
                #[inline(never)]
                #[kanitool::fn_marker = "kani_register_loop_contract"]
                const fn #register_ident<F: Fn() -> bool>(_f: &F, _transformed: usize) -> bool {
                    true
                }
                #(#modifies_stmts)*
                #loop_stmt
            }
            })
            .into()
        }
    } else if has_prev {
        quote_spanned!(original_span =>
        {
        if (#loop_guard) {
            #(#onentry_decl_stms)*
            #(#prev_decl_stms)*
            let mut #loop_body_closure = ||
            #loop_body;
            let (#loop_body_closure_ret_1, #loop_body_closure_ret_2) = #loop_body_closure ();
            if #loop_body_closure_ret_2.is_some() {
                return #loop_body_closure_ret_2.unwrap();
            }
            if #loop_body_closure_ret_1 {
                // Dummy function used to force the compiler to capture the environment.
                // We cannot call closures inside constant functions.
                // This function gets replaced by `kani::internal::call_closure`.
                #[inline(never)]
                #[kanitool::fn_marker = "kani_register_loop_contract"]
                const fn #register_ident<F: Fn() -> bool>(_f: &F, _transformed: usize) -> bool {
                    true
                }
                #(#modifies_stmts)*
                #loop_stmt
            }
            else {
                kani::panic_assert(
                    #inv_bracketed,
                    concat!("assertion failed: ", stringify!(#inv_expr)),
                );
            };
        }
        })
        .into()
    } else {
        quote_spanned!(original_span =>
        {
        #(#onentry_decl_stms)*
        // Dummy function used to force the compiler to capture the environment.
        // We cannot call closures inside constant functions.
        // This function gets replaced by `kani::internal::call_closure`.
        #[inline(never)]
        #[kanitool::fn_marker = "kani_register_loop_contract"]
        const fn #register_ident<F: Fn() -> bool>(_f: &F, _transformed: usize) -> bool {
            true
        }
        #(#modifies_stmts)*
        #loop_stmt
        })
        .into()
    };
    ret
}

fn generate_unique_id_from_span(stmt: &Stmt) -> String {
    // Extract the span of the expression
    let span = stmt.span().unwrap();

    // Get the start and end line and column numbers
    let start = span.start();
    let end = span.end();

    // Create a tuple of location information (file path, start line, start column, end line, end column)
    format!("_{:?}_{:?}_{:?}_{:?}", start.line(), start.column(), end.line(), end.column())
}

/// Implements the `#[kani::loop_modifies(target1, target2, ...)]` attribute.
///
/// The clause belongs to the `#[kani::loop_invariant]` of the loop, which takes the
/// `#[kani::loop_modifies]` attributes of the loop and binds their targets right before the loop
/// (see `take_loop_modifies`). This macro only runs if the clause is written before the
/// invariant: it then leaves the clause on the loop as `#[kanitool::loop_modifies]`, which
/// `#[kani::loop_invariant]` takes as well (the path `kani` may not be in scope, e.g. in the
/// standard library). A clause on a loop without a loop invariant is ignored with a warning,
/// since Kani does not abstract such a loop.
pub fn loop_modifies(attr: TokenStream, item: TokenStream) -> TokenStream {
    let targets = proc_macro2::TokenStream::from(attr.clone());
    // Check that the targets parse.
    let _ = parse_macro_input!(attr with Punctuated::<Expr, Token![,]>::parse_terminated);
    let original_item = item.clone();
    let LoopInput(mut loop_stmt) = parse_macro_input!(item as LoopInput);
    match loop_attrs_mut(&mut loop_stmt) {
        Some(attrs) if attrs.iter().any(is_loop_invariant_attr) => {
            attrs.push(parse_quote!(#[kanitool::loop_modifies(#targets)]));
            quote!(#loop_stmt).into()
        }
        _ => Diagnostic::spanned(
            proc_macro2::Span::call_site(),
            Level::Warning,
            "found `#[kani::loop_modifies]` that is not attached to a loop with \
             `#[kani::loop_invariant]`. The modifies clause will be ignored."
                .to_string(),
        )
        .emit_as_item_tokens_or(original_item.into())
        .into(),
    }
}

/// Implements the `#[kani::loop_decreases(expr1, expr2, ...)]` attribute.
///
/// A decreases clause specifies a measure that must strictly decrease at every
/// iteration of a loop, proving termination. The macro creates a local binding
/// `let kani_loop_decreases = (expr1, expr2, ...);` which the compiler detects
/// during codegen and attaches to the loop's goto statement as a CBMC
/// `#spec_decreases` annotation. CBMC's `goto-instrument` then instruments the
/// termination check (record old value → execute body → assert new < old).
///
/// For multi-dimensional decreases, CBMC uses lexicographic ordering.
pub fn loop_decreases(attr: TokenStream, item: TokenStream) -> TokenStream {
    let decreases = parse_macro_input!(attr with Punctuated::<Expr, Token![,]>::parse_terminated)
        .into_iter()
        .collect::<Vec<Expr>>();
    if let Some(early_exit) =
        decreases.iter().find_map(|expr| early_exit_error(expr, "loop_decreases"))
    {
        early_exit.emit();
        return item;
    }
    if decreases.len() > 1 {
        return syn::Error::new(
            proc_macro2::Span::call_site(),
            "multi-dimensional `#[kani::loop_decreases]` (multiple comma-separated expressions) \
             is not yet supported and may produce unsound results. \
             Use a single expression instead.",
        )
        .to_compile_error()
        .into();
    }
    let loop_decreases_name: String = "kani_loop_decreases".to_owned();
    let loop_decreases_ident = format_ident!("{}", loop_decreases_name);
    let reject_moves_stmt = reject_moves(quote!((#(#decreases),*)));
    // The measure is evaluated as a clause, where codegen finds the assignment of its binding.
    // The binding is in a block of the evaluation, so that the binding and the temporaries that
    // it keeps alive are dropped in the evaluation, where their destructors are checked: codegen
    // uses the right-hand side of the assignment, not the binding.
    //
    // A reference to the binding is passed to a function, so that the MIR optimizations of rustc
    // keep the assignment of the binding, which codegen needs to find the measure. Otherwise, if
    // the measure is a variable that is assigned only once, copy propagation replaces the binding
    // by that variable, and if the measure is a constant, the binding is replaced by the constant.
    // The function has an empty body, so the clause effect check takes its call for trivial. The
    // marker keeps autoharness from generating a harness for this function.
    let loop_decreases_stmts: Vec<Stmt> = parse_quote! {
        #reject_moves_stmt
        #[inline(never)]
        #[kanitool::fn_marker = "kani_keep_loop_decreases_binding"]
        const fn kani_keep_loop_decreases_binding<T>(_binding: &T) {}
        kani::internal::enter_contract_clause();
        {
            let #loop_decreases_ident = (#(#decreases),*);
            kani_keep_loop_decreases_binding(&#loop_decreases_ident);
        }
        kani::internal::clause_effects_check(());
        kani::internal::exit_contract_clause();
    };
    let LoopInput(loop_stmt) = parse_macro_input!(item as LoopInput);
    if is_callee_loop_stmt(&loop_stmt) {
        return Diagnostic::spanned(
            loop_stmt.span(),
            Level::Error,
            "`#[kani::loop_decreases]` is not supported on call-site loop contracts or `let` bindings",
        )
        .emit_as_item_tokens()
        .into();
    }
    let ret: TokenStream = quote!(
    {
        #(#loop_decreases_stmts)*
        #loop_stmt
    })
    .into();
    ret
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loop_input_accepts_match_arm_separator() {
        let parsed: LoopInput = syn::parse2(quote! {
            #[kani::loop_modifies(&x)]
            loop { break x; },
        })
        .unwrap();
        assert!(matches!(parsed.0, Stmt::Expr(Expr::Loop(_), None)));
        let stmt = parsed.0;
        assert!(!quote!(#stmt).to_string().ends_with(','));
    }

    #[test]
    fn loop_input_accepts_statement_and_tail_expression() {
        for tokens in [
            quote!(loop {}),
            quote!(while x > 0 { x -= 1; };),
            quote!(while x > 0 {
                x -= 1;
            },),
            quote!(for x in a {
                consume(x);
            },),
            quote!(for x in a { consume(x); };),
        ] {
            let parsed: LoopInput = syn::parse2(tokens).unwrap();
            assert!(matches!(parsed.0, Stmt::Expr(_, _)));
        }
    }

    #[test]
    fn loop_input_rejects_invalid_input() {
        for tokens in [quote!(loop {};,), quote!(42), quote!({ loop {} }), quote!(loop {}, extra)] {
            assert!(syn::parse2::<LoopInput>(tokens).is_err());
        }
    }

    fn attr_paths(attrs: &[syn::Attribute]) -> Vec<String> {
        attrs
            .iter()
            .map(|attr| {
                attr.path()
                    .segments
                    .iter()
                    .map(|seg| seg.ident.to_string())
                    .collect::<Vec<_>>()
                    .join("::")
            })
            .collect()
    }

    /// The `while` loop that replaces a `for` loop keeps the label and the attributes that follow
    /// `#[kani::loop_invariant]`, so that they still expand on the rewritten loop.
    #[test]
    fn for_loop_rewrite_keeps_label_and_attributes() {
        let for_loop: ExprForLoop = parse_quote! {
            #[kani::loop_modifies(&s)]
            #[kani::loop_decreases(n)]
            'outer: for x in a {
                s += x;
            }
        };
        let (stmt, extras) = transform_for_to_loop(for_loop, "_1_2_3_4");
        assert!(extras.is_some());
        let Stmt::Expr(Expr::While(while_loop), _) = stmt else {
            panic!("the `for` loop should be rewritten into a `while` loop")
        };
        assert_eq!(
            while_loop.label.map(|label| label.name.ident.to_string()),
            Some("outer".into())
        );
        assert_eq!(attr_paths(&while_loop.attrs), ["kani::loop_modifies", "kani::loop_decreases"]);
    }

    /// The other `#[kani::loop_invariant]` attributes of a loop are taken out of the loop, so
    /// that their invariants are combined with the first one, and the other attributes are kept.
    #[test]
    fn other_loop_invariants_are_taken() {
        let mut loop_stmt: Stmt = parse_quote! {
            #[kani::loop_invariant(a)]
            #[kani::loop_modifies(&s)]
            #[kani::loop_invariant(b)]
            for x in v {
                s += x;
            }
        };
        let invariants = take_other_loop_invariants(&mut loop_stmt).unwrap();
        let expected: [Expr; 2] = [parse_quote!(a), parse_quote!(b)];
        assert!(invariants == expected);
        let Stmt::Expr(Expr::ForLoop(for_loop), _) = loop_stmt else {
            panic!("the statement should still be a `for` loop")
        };
        assert_eq!(attr_paths(&for_loop.attrs), ["kani::loop_modifies"]);
    }

    /// The `#[kani::loop_modifies]` attributes of a loop are taken out of the loop, so that
    /// `#[kani::loop_invariant]` binds their targets right before the loop, and the other
    /// attributes are kept.
    #[test]
    fn loop_modifies_are_taken() {
        let mut loop_stmt: Stmt = parse_quote! {
            #[kani::loop_modifies(&a)]
            #[kani::loop_decreases(n)]
            #[loop_modifies(&b, &c)]
            #[kani::loop_modifies]
            #[kanitool::loop_modifies(&d)]
            while n > 0 {
                n -= 1;
            }
        };
        let targets = take_loop_modifies(&mut loop_stmt).unwrap().unwrap();
        let expected: [Expr; 4] =
            [parse_quote!(&a), parse_quote!(&b), parse_quote!(&c), parse_quote!(&d)];
        assert!(targets == expected);
        let Stmt::Expr(Expr::While(while_loop), _) = &loop_stmt else {
            panic!("the statement should still be a `while` loop")
        };
        assert_eq!(attr_paths(&while_loop.attrs), ["kani::loop_decreases"]);
        assert!(take_loop_modifies(&mut loop_stmt).unwrap().is_none());
        let mut loop_stmt: Stmt = parse_quote! {
            #[kani::loop_modifies = &a]
            loop {}
        };
        assert!(take_loop_modifies(&mut loop_stmt).is_err());
    }

    /// The binding of a clause with a single target is a tuple, which MIR optimizations do not
    /// merge with the target.
    #[test]
    fn loop_modifies_binding_is_a_tuple() {
        let stmts = loop_modifies_binding(&[parse_quote!(p)]);
        let expected: Stmt = parse_quote! { kani_loop_modifies = (p,); };
        // The binding is assigned in the evaluation of the clause.
        assert!(stmts.contains(&expected));
    }
}
