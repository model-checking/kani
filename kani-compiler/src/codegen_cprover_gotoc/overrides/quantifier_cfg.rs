// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Pure extraction of quantifier predicates from closure GOTO CFGs.

use crate::codegen_cprover_gotoc::context::simplify_overflow_result;
use cbmc::goto_program::{Expr, Stmt, StmtBody, SymbolTable, Type};
use cbmc::{InternedString, goto_program::ExprValue};
use std::collections::{HashMap, HashSet};

/// Extract the return expression from a closure body by symbolically evaluating
/// its acyclic GOTO CFG into a pure expression (using conditional expressions
/// for `if`, `&&`, `||`, and `match` branches) with join-point merging so
/// sequential branches (`(a && b) == (c && d)`) do not duplicate downstream code.
///
/// Returns `None` if the reachable CFG contains cycles, unsupported statements
/// (such as function calls or writes to non-symbol places), side-effecting
/// branch conditions, unresolved local variables, unsupported statement
/// expressions, or an expression larger than the size budget, signaling the
/// caller to fall back to the closure-call path.
pub(super) fn extract_return_expr(stmt: &Stmt, symbol_table: &SymbolTable) -> Option<Expr> {
    let cfg = build_quantifier_cfg(stmt)?;
    let topo = quantifier_cfg_topo_order(&cfg)?;

    let mut incoming: Vec<Vec<QuantifierState>> = vec![Vec::new(); cfg.blocks.len()];
    incoming[0].push(QuantifierState { guard: Vec::new(), env: HashMap::new() });

    let mut returns: Vec<(Vec<GuardAtom>, Expr)> = Vec::new();
    let mut declared_locals: HashSet<InternedString> = HashSet::new();
    let mut next_id: u64 = 1;

    {
        let mut evaluator = QuantifierEvaluator {
            label_to_block: &cfg.label_to_block,
            incoming: &mut incoming,
            returns: &mut returns,
            declared_locals: &mut declared_locals,
            next_id: &mut next_id,
            symbol_table,
        };
        for &block_id in &topo {
            let edges = std::mem::take(&mut evaluator.incoming[block_id]);
            if edges.is_empty() {
                continue;
            }
            let state = merge_quantifier_states(edges, &mut *evaluator.next_id)?;
            let fallthrough = (block_id + 1 < cfg.blocks.len()).then_some(block_id + 1);
            evaluator.eval_stmts(&cfg.blocks[block_id], fallthrough, state)?;
        }
    }

    let final_expr = merge_quantifier_returns(returns)?;
    if expr_contains_any_symbol(&final_expr, &declared_locals)
        || !quantifier_expr_within_limit(&final_expr)
    {
        return None;
    }
    Some(final_expr)
}

/// Upper bound on the size of a pure quantifier predicate expression (number of expression
/// nodes). Joins duplicate incoming values, so sequential branches can otherwise grow the
/// expression exponentially; exceeding the bound falls back to the closure-call path.
const QUANTIFIER_EXPRESSION_LIMIT: usize = 8192;

/// Check whether `expr` has at most [`QUANTIFIER_EXPRESSION_LIMIT`] expression nodes.
pub(super) fn quantifier_expr_within_limit(expr: &Expr) -> bool {
    fn count_all(exprs: &[Expr], remaining: &mut usize) -> bool {
        exprs.iter().all(|e| count(e, remaining))
    }
    fn count(expr: &Expr, remaining: &mut usize) -> bool {
        use ExprValue::*;
        if *remaining == 0 {
            return false;
        }
        *remaining -= 1;
        match expr.value() {
            AddressOf(e)
            | ArrayOf { elem: e }
            | ByteExtract { e, .. }
            | Dereference(e)
            | Member { lhs: e, .. }
            | SelfOp { e, .. }
            | Typecast(e)
            | Union { value: e, .. }
            | UnOp { e, .. } => count(e, remaining),
            Array { elems } | Vector { elems } | Struct { values: elems } => {
                count_all(elems, remaining)
            }
            Assign { left, right } => count(left, remaining) && count(right, remaining),
            BinOp { lhs, rhs, .. }
            | Index { array: lhs, index: rhs }
            | ReadOk { ptr: lhs, size: rhs } => count(lhs, remaining) && count(rhs, remaining),
            Forall { variable, domain } | Exists { variable, domain } => {
                count(variable, remaining) && count(domain, remaining)
            }
            If { c, t, e } => count(c, remaining) && count(t, remaining) && count(e, remaining),
            FunctionCall { function, arguments } => {
                count(function, remaining) && count_all(arguments, remaining)
            }
            ShuffleVector { vector1, vector2, indexes } => {
                count(vector1, remaining)
                    && count(vector2, remaining)
                    && count_all(indexes, remaining)
            }
            StatementExpression { .. } => true,
            Symbol { .. }
            | IntConstant(_)
            | BoolConstant(_)
            | CBoolConstant(_)
            | DoubleConstant(_)
            | FloatConstant(_)
            | Float16Constant(_)
            | Float128Constant(_)
            | PointerConstant(_)
            | StringConstant { .. }
            | Nondet
            | EmptyUnion => true,
        }
    }
    let mut remaining = QUANTIFIER_EXPRESSION_LIMIT;
    count(expr, &mut remaining)
}

/// The subset of expressions that may appear inside a flattened arithmetic/division statement
/// expression. It excludes function calls, nondeterminism, and nested statement expressions so
/// that those keep going through the closure-call path. Pointer dereferences are allowed because
/// closure captures are loaded through them; pointer-check assertions are still rejected because
/// their conditions use unsupported calls.
fn is_flattenable_quantifier_operand(expr: &Expr) -> bool {
    use ExprValue::*;
    let operand = |e: &Expr| is_flattenable_quantifier_operand(e);
    match expr.value() {
        Symbol { .. }
        | IntConstant(_)
        | BoolConstant(_)
        | CBoolConstant(_)
        | DoubleConstant(_)
        | FloatConstant(_)
        | Float16Constant(_)
        | Float128Constant(_)
        | PointerConstant(_)
        | EmptyUnion => true,
        Typecast(e) | UnOp { e, .. } | Member { lhs: e, .. } | Dereference(e) => operand(e),
        BinOp { lhs, rhs, .. } | Index { array: lhs, index: rhs } => operand(lhs) && operand(rhs),
        If { c, t, e } => operand(c) && operand(t) && operand(e),
        Struct { values } => values.iter().all(operand),
        Array { elems } | Vector { elems } => elems.iter().all(operand),
        _ => false,
    }
}

/// Flatten Kani's statement expressions for checked arithmetic and integer division/remainder
/// into pure expressions. Assertions and assumptions inside the statement expression are dropped
/// (see #5141); anything outside the supported arithmetic subset returns `None`.
fn flatten_quantifier_expr(expr: &Expr, symbol_table: &SymbolTable) -> Option<Expr> {
    let result = if matches!(expr.value(), ExprValue::StatementExpression { .. }) {
        flatten_statement_expression(expr, symbol_table)?
    } else {
        expr.clone().try_map_children(&mut |child| flatten_quantifier_expr(&child, symbol_table))?
    };
    let result = simplify_overflow_result(&result);
    quantifier_expr_within_limit(&result).then_some(result)
}

fn flatten_statement_expression(expr: &Expr, symbol_table: &SymbolTable) -> Option<Expr> {
    let ExprValue::StatementExpression { statements, .. } = expr.value() else {
        return Some(expr.clone());
    };
    let mut locals = HashMap::new();
    let mut final_expr = None;
    flatten_statement_expression_stmts(statements, &mut locals, &mut final_expr, symbol_table)?;
    let final_expr = final_expr?;
    let resolved = resolve_quantifier_locals(&final_expr, &locals, symbol_table)?;
    let resolved = simplify_overflow_result(&resolved);
    if resolved.is_side_effect() || !is_flattenable_quantifier_operand(&resolved) {
        return None;
    }
    let location = *expr.location();
    Some(resolved.with_location(location))
}

fn flatten_statement_expression_stmts(
    statements: &[Stmt],
    locals: &mut HashMap<InternedString, Expr>,
    final_expr: &mut Option<Expr>,
    symbol_table: &SymbolTable,
) -> Option<()> {
    for stmt in statements {
        match stmt.body() {
            StmtBody::Skip | StmtBody::Dead(_) => {}
            StmtBody::Decl { lhs, value } => {
                let ExprValue::Symbol { identifier } = lhs.value() else {
                    return None;
                };
                if let Some(value) = value {
                    let value = flatten_quantifier_expr(value, symbol_table)?;
                    let value = resolve_quantifier_locals(&value, locals, symbol_table)?;
                    if value.is_side_effect() || !is_flattenable_quantifier_operand(&value) {
                        return None;
                    }
                    locals.insert(*identifier, value);
                } else {
                    locals.remove(identifier);
                }
            }
            StmtBody::Assign { lhs, rhs } => {
                let ExprValue::Symbol { identifier } = lhs.value() else {
                    return None;
                };
                let rhs = flatten_quantifier_expr(rhs, symbol_table)?;
                let rhs = resolve_quantifier_locals(&rhs, locals, symbol_table)?;
                if rhs.is_side_effect() || !is_flattenable_quantifier_operand(&rhs) {
                    return None;
                }
                locals.insert(*identifier, rhs);
            }
            StmtBody::Assert { cond, .. } | StmtBody::Assume { cond } => {
                let cond = flatten_quantifier_expr(cond, symbol_table)?;
                let cond = resolve_quantifier_locals(&cond, locals, symbol_table)?;
                if cond.is_side_effect() || !is_flattenable_quantifier_operand(&cond) {
                    return None;
                }
            }
            StmtBody::Expression(expr) => {
                let expr = flatten_quantifier_expr(expr, symbol_table)?;
                let expr = resolve_quantifier_locals(&expr, locals, symbol_table)?;
                if expr.is_side_effect() || !is_flattenable_quantifier_operand(&expr) {
                    return None;
                }
                *final_expr = Some(expr);
            }
            StmtBody::Block(inner) | StmtBody::AtomicBlock(inner) => {
                flatten_statement_expression_stmts(inner, locals, final_expr, symbol_table)?;
            }
            _ => return None,
        }
    }
    Some(())
}

fn resolve_quantifier_expr_with<F>(
    expr: &Expr,
    lookup: &F,
    symbol_table: &SymbolTable,
) -> Option<Expr>
where
    F: Fn(&InternedString) -> Option<Expr>,
{
    let (resolved, _) = expr.clone().substitute_quantifier_captures(lookup, symbol_table);
    quantifier_expr_within_limit(&resolved).then_some(resolved)
}

fn resolve_quantifier_locals(
    expr: &Expr,
    locals: &HashMap<InternedString, Expr>,
    symbol_table: &SymbolTable,
) -> Option<Expr> {
    resolve_quantifier_expr_with(
        expr,
        &|sym: &InternedString| locals.get(sym).cloned(),
        symbol_table,
    )
}

struct QuantifierCfg<'a> {
    blocks: Vec<Vec<&'a Stmt>>,
    label_to_block: HashMap<InternedString, usize>,
}

#[derive(Clone)]
struct GuardAtom {
    branch_id: u64,
    arm: usize,
    total_arms: usize,
    expr: Expr,
}

#[derive(Clone)]
struct QuantifierState {
    guard: Vec<GuardAtom>,
    env: HashMap<InternedString, (Expr, u64)>,
}

/// Flatten top-level `Block`s and split on `Label`s into basic blocks.
///
/// Kani emits `Label { label, body: Skip }` followed by sibling statements in
/// the enclosing block, so splitting on labels maps each `Goto` destination to
/// the full basic block starting at that label.
fn build_quantifier_cfg<'a>(stmt: &'a Stmt) -> Option<QuantifierCfg<'a>> {
    let mut blocks: Vec<Vec<&'a Stmt>> = vec![Vec::new()];
    let mut label_to_block: HashMap<InternedString, usize> = HashMap::new();
    flatten_into_blocks(stmt, &mut blocks, &mut label_to_block)?;
    Some(QuantifierCfg { blocks, label_to_block })
}

fn flatten_into_blocks<'a>(
    stmt: &'a Stmt,
    blocks: &mut Vec<Vec<&'a Stmt>>,
    label_to_block: &mut HashMap<InternedString, usize>,
) -> Option<()> {
    match stmt.body() {
        StmtBody::Block(stmts) => {
            for s in stmts {
                flatten_into_blocks(s, blocks, label_to_block)?;
            }
        }
        StmtBody::Label { label, body } => {
            // `blocks` is initialized with one block and only grows, so it is never empty.
            if !blocks.last().unwrap().is_empty() {
                blocks.push(Vec::new());
            }
            let block_id = blocks.len() - 1;
            if label_to_block.insert(*label, block_id).is_some() {
                return None;
            }
            flatten_into_blocks(body, blocks, label_to_block)?;
        }
        // Invariant: `blocks` is never empty (initialized with one block).
        _ => blocks.last_mut().unwrap().push(stmt),
    }
    Some(())
}

/// Discover reachable blocks from block `0` and compute a topological order
/// via Kahn's algorithm. Returns `None` if any reachable block contains a
/// cycle or an unsupported statement.
fn quantifier_cfg_topo_order(cfg: &QuantifierCfg<'_>) -> Option<Vec<usize>> {
    let n = cfg.blocks.len();
    let mut succs: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut visited = vec![false; n];
    let mut queue = std::collections::VecDeque::new();
    visited[0] = true;
    queue.push_back(0);

    let mut reachable_count = 0usize;
    while let Some(b) = queue.pop_front() {
        reachable_count += 1;
        let mut block_succs = Vec::new();
        let can_fallthrough =
            collect_stmts_successors(&cfg.blocks[b], &cfg.label_to_block, &mut block_succs)?;
        if can_fallthrough {
            if b + 1 < n {
                block_succs.push(b + 1);
            } else {
                // Reachable path falls off the end of the function without returning.
                return None;
            }
        }
        block_succs.sort_unstable();
        block_succs.dedup();
        for &next in &block_succs {
            if !visited[next] {
                visited[next] = true;
                queue.push_back(next);
            }
        }
        succs[b] = block_succs;
    }

    let mut in_degree = vec![0usize; n];
    for (b, bs) in succs.iter().enumerate() {
        if visited[b] {
            for &next in bs {
                in_degree[next] += 1;
            }
        }
    }

    let mut ready = std::collections::VecDeque::new();
    for (b, (&is_visited, &deg)) in visited.iter().zip(&in_degree).enumerate() {
        if is_visited && deg == 0 {
            ready.push_back(b);
        }
    }

    let mut topo = Vec::with_capacity(reachable_count);
    while let Some(b) = ready.pop_front() {
        topo.push(b);
        for &next in &succs[b] {
            in_degree[next] -= 1;
            if in_degree[next] == 0 {
                ready.push_back(next);
            }
        }
    }

    if topo.len() != reachable_count {
        // Reachable cycle detected.
        return None;
    }
    Some(topo)
}

/// Collect static successor block IDs of a statement slice.
/// Returns `Some(true)` if control may fall through past the end of `stmts`,
/// `Some(false)` if all paths terminate (`Goto` or `Return`), or `None` if an
/// unsupported statement is encountered.
fn collect_stmts_successors(
    stmts: &[&Stmt],
    label_to_block: &HashMap<InternedString, usize>,
    succs: &mut Vec<usize>,
) -> Option<bool> {
    for stmt in stmts {
        if !collect_stmt_successors(stmt, label_to_block, succs)? {
            return Some(false);
        }
    }
    Some(true)
}

fn collect_stmt_successors(
    stmt: &Stmt,
    label_to_block: &HashMap<InternedString, usize>,
    succs: &mut Vec<usize>,
) -> Option<bool> {
    match stmt.body() {
        StmtBody::Skip
        | StmtBody::Dead(_)
        | StmtBody::Assert { .. }
        | StmtBody::Assume { .. }
        | StmtBody::Expression(_)
        | StmtBody::Decl { .. }
        | StmtBody::Assign { .. } => Some(true),
        StmtBody::Return(Some(_)) => Some(false),
        StmtBody::Goto { dest, .. } => {
            succs.push(*label_to_block.get(dest)?);
            Some(false)
        }
        StmtBody::Block(inner) => {
            let refs: Vec<&Stmt> = inner.iter().collect();
            collect_stmts_successors(&refs, label_to_block, succs)
        }
        StmtBody::Label { body, .. } => collect_stmt_successors(body, label_to_block, succs),
        StmtBody::Ifthenelse { t, e, .. } => {
            let t_fall = collect_stmt_successors(t, label_to_block, succs)?;
            let e_fall = match e {
                Some(e_stmt) => collect_stmt_successors(e_stmt, label_to_block, succs)?,
                None => true,
            };
            Some(t_fall || e_fall)
        }
        StmtBody::Switch { cases, default, .. } => {
            for case in cases {
                // Reject C-style fallthrough between switch cases.
                if collect_stmt_successors(case.body(), label_to_block, succs)? {
                    return None;
                }
            }
            let def_fall = match default {
                Some(def_stmt) => collect_stmt_successors(def_stmt, label_to_block, succs)?,
                None => true,
            };
            Some(def_fall)
        }
        StmtBody::AtomicBlock(_)
        | StmtBody::Break
        | StmtBody::Continue
        | StmtBody::For { .. }
        | StmtBody::FunctionCall { .. }
        | StmtBody::Return(None)
        | StmtBody::While { .. } => None,
    }
}

/// Convert `expr` to `Type::Bool` if it is a boolean or integer expression.
fn to_quantifier_bool(expr: Expr) -> Option<Expr> {
    if expr.typ().is_bool() || expr.typ().is_c_bool() || expr.typ().is_integer() {
        Some(expr.cast_to(Type::bool()))
    } else {
        None
    }
}

/// Conjoin a slice of `GuardAtom`s into a single `Type::Bool` expression.
fn conjoin_guard_atoms(atoms: &[GuardAtom]) -> Expr {
    let mut iter = atoms.iter();
    let Some(first) = iter.next() else {
        return Expr::bool_true();
    };
    iter.fold(first.expr.clone(), |acc, atom| acc.and(atom.expr.clone()))
}

/// Longest common prefix length of `GuardAtom` vectors across non-empty `guards`.
fn common_guard_prefix_len<'a>(guards: impl Iterator<Item = &'a [GuardAtom]>) -> usize {
    let mut iter = guards;
    let Some(first) = iter.next() else {
        return 0;
    };
    let mut prefix = first.len();
    for g in iter {
        prefix = prefix.min(g.len());
        let mut i = 0;
        while i < prefix && g[i].branch_id == first[i].branch_id && g[i].arm == first[i].arm {
            i += 1;
        }
        prefix = i;
    }
    prefix
}

/// Merge incoming states at a basic block join point.
fn merge_quantifier_states(
    mut edges: Vec<QuantifierState>,
    next_id: &mut u64,
) -> Option<QuantifierState> {
    if edges.len() == 1 {
        // Invariant: `edges.len() == 1`.
        return Some(edges.pop().unwrap());
    }

    let prefix_len = common_guard_prefix_len(edges.iter().map(|s| s.guard.as_slice()));
    let rel_conds: Vec<Expr> =
        edges.iter().map(|s| conjoin_guard_atoms(&s.guard[prefix_len..])).collect();

    // Check whether all incoming edges form a complete partition of one branch
    // decision right after `prefix_len`. If so, pop that branch decision cleanly.
    let mut merged_guard = edges[0].guard[..prefix_len].to_vec();
    let is_complete_partition = edges.iter().all(|s| s.guard.len() == prefix_len + 1) && {
        let first_atom = &edges[0].guard[prefix_len];
        let mut seen_arms = HashSet::new();
        edges.iter().all(|s| {
            let atom = &s.guard[prefix_len];
            atom.branch_id == first_atom.branch_id
                && atom.total_arms == first_atom.total_arms
                && seen_arms.insert(atom.arm)
        }) && seen_arms.len() == first_atom.total_arms
    };
    if !is_complete_partition {
        let disj =
            rel_conds.iter().cloned().reduce(|acc, c| acc.or(c)).unwrap_or_else(Expr::bool_true);
        let merged_id = *next_id;
        *next_id += 1;
        merged_guard.push(GuardAtom { branch_id: merged_id, arm: 0, total_arms: 2, expr: disj });
    }

    // Merge variables that are defined on every incoming edge.
    let mut merged_env: HashMap<InternedString, (Expr, u64)> = HashMap::new();
    for (&sym, &(ref first_expr, first_ver)) in &edges[0].env {
        if !edges[1..].iter().all(|s| s.env.contains_key(&sym)) {
            continue;
        }
        if edges[1..].iter().all(|s| s.env[&sym].1 == first_ver) {
            merged_env.insert(sym, (first_expr.clone(), first_ver));
            continue;
        }
        // `edges` has at least two elements and all incoming edges contain `sym`.
        let mut acc = edges.last().unwrap().env[&sym].0.clone();
        for idx in (0..edges.len() - 1).rev() {
            acc = combine_quantifier_branches(
                rel_conds[idx].clone(),
                edges[idx].env[&sym].0.clone(),
                acc,
            )?;
        }
        let ver = *next_id;
        *next_id += 1;
        merged_env.insert(sym, (acc, ver));
    }

    Some(QuantifierState { guard: merged_guard, env: merged_env })
}

/// Merge all return expressions collected across the CFG.
fn merge_quantifier_returns(mut returns: Vec<(Vec<GuardAtom>, Expr)>) -> Option<Expr> {
    if returns.is_empty() {
        return None;
    }
    if returns.len() == 1 {
        // Invariant: `returns.len() == 1`.
        return Some(returns.pop().unwrap().1);
    }
    let prefix_len = common_guard_prefix_len(returns.iter().map(|(g, _)| g.as_slice()));
    // Invariant: `returns` is non-empty and has more than one element here.
    let mut acc = returns.last().unwrap().1.clone();
    for idx in (0..returns.len() - 1).rev() {
        let rel_cond = conjoin_guard_atoms(&returns[idx].0[prefix_len..]);
        acc = combine_quantifier_branches(rel_cond, returns[idx].1.clone(), acc)?;
    }
    Some(acc)
}

/// Substitute all currently bound local symbols in `expr` simultaneously. Each symbol in the
/// input is replaced at most once, and replacement expressions are not resolved again.
fn resolve_quantifier_expr(
    expr: &Expr,
    env: &HashMap<InternedString, (Expr, u64)>,
    symbol_table: &SymbolTable,
) -> Option<Expr> {
    resolve_quantifier_expr_with(
        expr,
        &|sym: &InternedString| env.get(sym).map(|(rhs, _)| rhs.clone()),
        symbol_table,
    )
}

/// Build `cond ? then_expr : else_expr`, simplifying trivial cases and returning
/// `None` if branch types disagree or the result exceeds the expression size budget.
fn combine_quantifier_branches(cond: Expr, then_expr: Expr, else_expr: Expr) -> Option<Expr> {
    if then_expr.typ() != else_expr.typ() {
        return None;
    }
    let result = match cond.value() {
        ExprValue::BoolConstant(true) | ExprValue::CBoolConstant(true) => then_expr,
        ExprValue::BoolConstant(false) | ExprValue::CBoolConstant(false) => else_expr,
        _ => cond.ternary(then_expr, else_expr),
    };
    quantifier_expr_within_limit(&result).then_some(result)
}

/// Symbolically execute `stmts` starting from `state`, depositing outgoing
/// edges into `incoming` or return values into `returns`.
struct QuantifierEvaluator<'a> {
    label_to_block: &'a HashMap<InternedString, usize>,
    incoming: &'a mut [Vec<QuantifierState>],
    returns: &'a mut Vec<(Vec<GuardAtom>, Expr)>,
    declared_locals: &'a mut HashSet<InternedString>,
    next_id: &'a mut u64,
    symbol_table: &'a SymbolTable,
}

impl QuantifierEvaluator<'_> {
    fn eval_stmts(
        &mut self,
        stmts: &[&Stmt],
        fallthrough: Option<usize>,
        mut state: QuantifierState,
    ) -> Option<()> {
        for (idx, stmt) in stmts.iter().enumerate() {
            let rest = &stmts[idx + 1..];
            match stmt.body() {
                // Statement assertions are ignored when extracting a pure predicate. With
                // `-Z valid-value-checks` or `-Z uninit-checks`, `build_quantifier_predicate` rejects
                // predicates that contain safety checks before calling this function. With the
                // default flags these checks (including MIR `Assert`/`Assume` pairs from bounds and
                // overflow checks) are dropped; see #5141.
                StmtBody::Skip
                | StmtBody::Dead(_)
                | StmtBody::Assert { .. }
                | StmtBody::Assume { .. } => {}
                StmtBody::Expression(expr) => {
                    let expr = flatten_quantifier_expr(expr, self.symbol_table)?;
                    if expr.is_side_effect() {
                        return None;
                    }
                }
                StmtBody::Decl { lhs, value } => {
                    let ExprValue::Symbol { identifier } = lhs.value() else {
                        return None;
                    };
                    self.declared_locals.insert(*identifier);
                    if let Some(val) = value {
                        let val = flatten_quantifier_expr(val, self.symbol_table)?;
                        let resolved =
                            resolve_quantifier_expr(&val, &state.env, self.symbol_table)?;
                        let ver = *self.next_id;
                        *self.next_id += 1;
                        state.env.insert(*identifier, (resolved, ver));
                    } else {
                        state.env.remove(identifier);
                    }
                }
                StmtBody::Assign { lhs, rhs } => {
                    let ExprValue::Symbol { identifier } = lhs.value() else {
                        return None;
                    };
                    let rhs = flatten_quantifier_expr(rhs, self.symbol_table)?;
                    let resolved = resolve_quantifier_expr(&rhs, &state.env, self.symbol_table)?;
                    let ver = *self.next_id;
                    *self.next_id += 1;
                    state.env.insert(*identifier, (resolved, ver));
                }
                StmtBody::Return(Some(expr)) => {
                    let expr = flatten_quantifier_expr(expr, self.symbol_table)?;
                    let resolved = resolve_quantifier_expr(&expr, &state.env, self.symbol_table)?;
                    self.returns.push((state.guard, resolved));
                    return Some(());
                }
                StmtBody::Goto { dest, .. } => {
                    let target = *self.label_to_block.get(dest)?;
                    self.incoming[target].push(state);
                    return Some(());
                }
                StmtBody::Block(inner) => {
                    let mut combined: Vec<&Stmt> = Vec::with_capacity(inner.len() + rest.len());
                    combined.extend(inner.iter());
                    combined.extend_from_slice(rest);
                    return self.eval_stmts(&combined, fallthrough, state);
                }
                StmtBody::Label { body, .. } => {
                    let mut combined: Vec<&Stmt> = Vec::with_capacity(1 + rest.len());
                    combined.push(body);
                    combined.extend_from_slice(rest);
                    return self.eval_stmts(&combined, fallthrough, state);
                }
                StmtBody::Ifthenelse { i, t, e } => {
                    let cond_flat = flatten_quantifier_expr(i, self.symbol_table)?;
                    let cond_raw =
                        resolve_quantifier_expr(&cond_flat, &state.env, self.symbol_table)?;
                    if cond_raw.is_side_effect() {
                        return None;
                    }
                    let cond = to_quantifier_bool(cond_raw)?;
                    let branch_id = *self.next_id;
                    *self.next_id += 1;

                    let mut then_state = state.clone();
                    then_state.guard.push(GuardAtom {
                        branch_id,
                        arm: 0,
                        total_arms: 2,
                        expr: cond.clone(),
                    });
                    let mut then_stmts: Vec<&Stmt> = Vec::with_capacity(1 + rest.len());
                    then_stmts.push(t);
                    then_stmts.extend_from_slice(rest);
                    self.eval_stmts(&then_stmts, fallthrough, then_state)?;

                    let mut else_state = state;
                    else_state.guard.push(GuardAtom {
                        branch_id,
                        arm: 1,
                        total_arms: 2,
                        expr: cond.not(),
                    });
                    let mut else_stmts: Vec<&Stmt> = Vec::with_capacity(1 + rest.len());
                    if let Some(e_stmt) = e {
                        else_stmts.push(e_stmt);
                    }
                    else_stmts.extend_from_slice(rest);
                    return self.eval_stmts(&else_stmts, fallthrough, else_state);
                }
                StmtBody::Switch { control, cases, default } => {
                    let ctrl_flat = flatten_quantifier_expr(control, self.symbol_table)?;
                    let ctrl = resolve_quantifier_expr(&ctrl_flat, &state.env, self.symbol_table)?;
                    if ctrl.is_side_effect() {
                        return None;
                    }
                    let branch_id = *self.next_id;
                    *self.next_id += 1;
                    let total_arms = cases.len() + 1;
                    let mut default_cond: Option<Expr> = None;

                    for (arm_idx, case) in cases.iter().enumerate() {
                        let case_flat = flatten_quantifier_expr(case.case(), self.symbol_table)?;
                        let case_val =
                            resolve_quantifier_expr(&case_flat, &state.env, self.symbol_table)?;
                        if case_val.is_side_effect() || ctrl.typ() != case_val.typ() {
                            return None;
                        }
                        let eq = ctrl.clone().eq(case_val);
                        let not_eq = eq.clone().not();
                        default_cond = Some(match default_cond {
                            Some(prev) => prev.and(not_eq),
                            None => not_eq,
                        });

                        let mut case_state = state.clone();
                        case_state.guard.push(GuardAtom {
                            branch_id,
                            arm: arm_idx,
                            total_arms,
                            expr: eq,
                        });
                        // Switch cases were already verified not to fall through.
                        self.eval_stmts(&[case.body()], None, case_state)?;
                    }

                    let mut default_state = state;
                    default_state.guard.push(GuardAtom {
                        branch_id,
                        arm: cases.len(),
                        total_arms,
                        expr: default_cond.unwrap_or_else(Expr::bool_true),
                    });
                    let mut default_stmts: Vec<&Stmt> = Vec::with_capacity(1 + rest.len());
                    if let Some(def_stmt) = default {
                        default_stmts.push(def_stmt);
                    }
                    default_stmts.extend_from_slice(rest);
                    return self.eval_stmts(&default_stmts, fallthrough, default_state);
                }
                StmtBody::AtomicBlock(_)
                | StmtBody::Break
                | StmtBody::Continue
                | StmtBody::For { .. }
                | StmtBody::FunctionCall { .. }
                | StmtBody::Return(None)
                | StmtBody::While { .. } => return None,
            }
        }

        let next_block = fallthrough?;
        self.incoming[next_block].push(state);
        Some(())
    }
}

/// Check whether `expr` references any symbol in `symbols`.
fn expr_contains_any_symbol(expr: &Expr, symbols: &HashSet<InternedString>) -> bool {
    use ExprValue::*;
    if symbols.is_empty() {
        return false;
    }
    let has = |e: &Expr| expr_contains_any_symbol(e, symbols);
    match expr.value() {
        Symbol { identifier } => symbols.contains(identifier),
        AddressOf(e)
        | ArrayOf { elem: e }
        | ByteExtract { e, .. }
        | Dereference(e)
        | Member { lhs: e, .. }
        | SelfOp { e, .. }
        | Typecast(e)
        | Union { value: e, .. }
        | UnOp { e, .. } => has(e),
        Array { elems } | Vector { elems } | Struct { values: elems } => elems.iter().any(has),
        Assign { left: lhs, right: rhs }
        | BinOp { lhs, rhs, .. }
        | Index { array: lhs, index: rhs }
        | ReadOk { ptr: lhs, size: rhs } => has(lhs) || has(rhs),
        Forall { variable, domain } | Exists { variable, domain } => has(variable) || has(domain),
        If { c, t, e } => has(c) || has(t) || has(e),
        FunctionCall { function, arguments } => has(function) || arguments.iter().any(has),
        ShuffleVector { vector1, vector2, indexes } => {
            has(vector1) || has(vector2) || indexes.iter().any(has)
        }
        StatementExpression { .. } => true,
        IntConstant(_)
        | BoolConstant(_)
        | CBoolConstant(_)
        | DoubleConstant(_)
        | FloatConstant(_)
        | Float16Constant(_)
        | Float128Constant(_)
        | PointerConstant(_)
        | StringConstant { .. }
        | Nondet
        | EmptyUnion => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cbmc::goto_program::Location;

    fn test_symbol_table() -> SymbolTable {
        SymbolTable::new(cbmc::MachineModel {
            alignment: 1,
            architecture: "x86_64".to_string(),
            bool_width: 8,
            char_is_unsigned: false,
            char_width: 8,
            double_width: 64,
            float_width: 32,
            int_width: 32,
            is_big_endian: false,
            long_double_width: 128,
            long_int_width: 64,
            long_long_int_width: 64,
            memory_operand_size: 4,
            null_is_zero: true,
            pointer_width: 64,
            rounding_mode: cbmc::RoundingMode::ToNearest,
            short_int_width: 16,
            single_width: 32,
            wchar_t_is_unsigned: false,
            wchar_t_width: 32,
            word_size: 64,
        })
    }

    #[test]
    fn extract_return_expr_rejects_cycles() {
        let loc = Location::none();
        let st = test_symbol_table();
        let body = Stmt::block(
            vec![
                Stmt::skip(loc).with_label("bb0"),
                Stmt::goto("bb1", loc),
                Stmt::skip(loc).with_label("bb1"),
                Stmt::goto("bb0", loc),
            ],
            loc,
        );
        assert!(extract_return_expr(&body, &st).is_none());
    }

    #[test]
    fn extract_return_expr_folds_branching_cfg() {
        let loc = Location::none();
        let st = test_symbol_table();
        let p = Expr::symbol_expression("p", Type::bool());
        let q = Expr::symbol_expression("q", Type::bool());
        let ret = Expr::symbol_expression("var_0", Type::bool());
        let body = Stmt::block(
            vec![
                Stmt::decl(ret.clone(), None, loc),
                Stmt::skip(loc).with_label("bb0"),
                Stmt::if_then_else(p.clone(), Stmt::goto("bb1", loc), None, loc),
                Stmt::goto("bb2", loc),
                Stmt::skip(loc).with_label("bb1"),
                Stmt::assign(ret.clone(), q.clone(), loc),
                Stmt::goto("bb3", loc),
                Stmt::skip(loc).with_label("bb2"),
                Stmt::assign(ret.clone(), Expr::bool_true(), loc),
                Stmt::goto("bb3", loc),
                Stmt::skip(loc).with_label("bb3"),
                Stmt::ret(Some(ret), loc),
            ],
            loc,
        );
        let extracted = extract_return_expr(&body, &st).expect("should fold acyclic diamond");
        let ExprValue::If { c, t, e } = extracted.value() else {
            panic!("expected If, got {extracted:?}");
        };
        let p_id: InternedString = "p".into();
        let q_id: InternedString = "q".into();
        assert!(matches!(c.value(), ExprValue::Symbol { identifier } if *identifier == p_id));
        assert!(matches!(t.value(), ExprValue::Symbol { identifier } if *identifier == q_id));
        assert!(matches!(e.value(), ExprValue::BoolConstant(true)));
    }

    #[test]
    fn extract_return_expr_rejects_oversized_expression() {
        let loc = Location::none();
        let st = test_symbol_table();
        let input = Expr::symbol_expression("input", Type::unsigned_int(8));
        let x = Expr::symbol_expression("x", Type::unsigned_int(8));
        let one = Expr::int_constant(1, Type::unsigned_int(8));
        let two = Expr::int_constant(2, Type::unsigned_int(8));
        let mut stmts =
            vec![Stmt::decl(x.clone(), Some(input), loc), Stmt::skip(loc).with_label("bb0")];
        // Each join duplicates `x` into the condition and both arms, tripling the expression.
        for k in 0..20 {
            let next = format!("bb{}", k + 1);
            let then_label = format!("then{k}");
            stmts.push(Stmt::if_then_else(
                x.clone().lt(two.clone()),
                Stmt::goto(then_label.clone(), loc),
                None,
                loc,
            ));
            stmts.push(Stmt::assign(x.clone(), x.clone().plus(one.clone()), loc));
            stmts.push(Stmt::goto(next.clone(), loc));
            stmts.push(Stmt::skip(loc).with_label(then_label));
            stmts.push(Stmt::assign(x.clone(), x.clone().mul(two.clone()), loc));
            stmts.push(Stmt::goto(next.clone(), loc));
            stmts.push(Stmt::skip(loc).with_label(next));
        }
        stmts.push(Stmt::ret(Some(x.lt(two)), loc));
        let body = Stmt::block(stmts, loc);
        assert!(extract_return_expr(&body, &st).is_none());
    }

    #[test]
    fn extract_return_expr_rejects_unresolved_local() {
        let loc = Location::none();
        let st = test_symbol_table();
        let ret = Expr::symbol_expression("var_0", Type::bool());
        let body = Stmt::block(
            vec![
                Stmt::decl(ret.clone(), None, loc),
                Stmt::skip(loc).with_label("bb0"),
                Stmt::ret(Some(ret), loc),
            ],
            loc,
        );
        assert!(extract_return_expr(&body, &st).is_none());
    }
}
