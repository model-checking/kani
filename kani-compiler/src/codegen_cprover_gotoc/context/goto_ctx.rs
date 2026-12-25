// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Kani can be thought of as a translator from an MIR context to a goto context.
//! This struct `GotocCtx<'tcx>` defined in this file, tracks both views of information.
//! In particular
//!   - `tcx` of the struct represents the MIR view
//!   - `symbol_table` represents the collected intermediate codegen results
//!   - the remaining fields represent temporary metadata held to assist in codegen.
//!
//! This file is for defining the data-structure itself.
//!   1. Defines `GotocCtx<'tcx>`
//!   2. Provides constructors, getters and setters for the context.
//!
//! Any MIR specific functionality (e.g. codegen etc) should live in specialized files that use
//! this structure as input.
use super::current_fn::CurrentFnCtx;
use super::vtable_ctx::VtableCtx;
use crate::codegen_cprover_gotoc::UnsupportedConstructs;
use crate::codegen_cprover_gotoc::overrides::{
    GotocHooks, QUANTIFIER_SAFETY_CHECK_ERROR, fn_hooks, has_quantifier_safety_check,
};
use crate::codegen_cprover_gotoc::utils::full_crate_name;
use crate::kani_middle::kani_functions::KaniFunction;
use crate::kani_middle::transform::BodyTransformation;
use crate::kani_queries::QueryDb;
use cbmc::goto_program::{
    CIntType, DatatypeComponent, Expr, ExprValue, Location, Stmt, StmtBody, SwitchCase, Symbol,
    SymbolTable, SymbolValues, Type, UnaryOperator,
};
use cbmc::utils::aggr_tag;
use cbmc::{InternedString, MachineModel};
use rustc_abi::{HasDataLayout, TargetDataLayout};
use rustc_data_structures::fx::FxHashMap;
use rustc_middle::ty::layout::{
    FnAbiError, FnAbiOf, FnAbiOfHelpers, FnAbiRequest, HasTyCtxt, HasTypingEnv, LayoutError,
    LayoutOfHelpers, TyAndLayout,
};
use rustc_middle::ty::{self, Ty, TyCtxt};
use rustc_public::mir::Body;
use rustc_public::mir::mono::Instance;
use rustc_public::rustc_internal;
use rustc_public::ty::{Allocation, FnDef, PolyFnSig};
use rustc_span::Span;
use rustc_span::respan;
use rustc_span::span_bug;
use rustc_target::callconv::FnAbi;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Debug;

/// A minimal context needed for recording our results. This allows us to move ownership of the
/// other fields of a [GotocCtx] for use elsewhere by calling the `split()` method on it.
///
/// For example, we do not use the `symbol_table` field of a [GotocCtx] when recording results, so ownership
/// can be directly moved to the thread handling file exporting, avoiding a clone!
pub struct MinimalGotocCtx {
    /// A map of unsupported constructs that were found while codegen
    pub unsupported_constructs: UnsupportedConstructs,
    /// A map of concurrency constructs that are treated sequentially.
    /// We collect them and print one warning at the end if not empty instead of printing one
    /// warning at each occurrence.
    pub concurrent_constructs: UnsupportedConstructs,
    /// If there exist some usage of loop contracts int context.
    pub has_loop_contracts: bool,
}

pub struct GotocCtx<'tcx, 'r> {
    /// the typing context
    pub tcx: TyCtxt<'tcx>,
    /// a snapshot of the query values. The queries shouldn't change at this point,
    /// so we just keep a copy.
    pub queries: QueryDb,
    /// the generated symbol table for gotoc
    pub symbol_table: SymbolTable,
    pub hooks: GotocHooks,
    /// the full crate name, including versioning info
    pub full_crate_name: String,
    /// a global counter for generating unique names for global variables
    pub global_var_count: u64,
    /// map a global allocation to a name in the symbol table
    pub alloc_map: FxHashMap<Allocation, String>,
    /// map (trait, method) pairs to possible implementations
    pub vtable_ctx: VtableCtx,
    pub current_fn: Option<CurrentFnCtx<'tcx>>,
    pub type_map: FxHashMap<InternedString, Ty<'tcx>>,
    /// map from symbol identifier to string literal
    /// TODO: consider making the map from Expr to String instead
    pub str_literals: FxHashMap<InternedString, String>,
    /// a global counter for generating unique IDs for checks
    pub global_checks_count: u64,
    /// A map of unsupported constructs that were found while codegen
    pub unsupported_constructs: UnsupportedConstructs,
    /// A map of concurrency constructs that are treated sequentially.
    /// We collect them and print one warning at the end if not empty instead of printing one
    /// warning at each occurrence.
    pub concurrent_constructs: UnsupportedConstructs,
    /// The body transformation agent.
    pub transformer: &'r mut BodyTransformation,
    /// If there exist some usage of loop contracts int context.
    pub has_loop_contracts: bool,
    /// The targets of the loop modifies clause of each loop whose clause binding has been
    /// generated but whose loop latch has not, by the instance of the function that contains the
    /// loop and the instance of the register function of the loop. A loop without an entry has no
    /// clause, which is not the same as a clause without targets.
    pub loop_modifies: HashMap<(Instance, Instance), Vec<Expr>>,
    /// The location of the MIR statement or terminator being codegen'd. Valid only inside one:
    /// `Location::none()` otherwise, since it is cleared after each basic block.
    pub current_stmt_loc: Location,
    /// Source spans of quantified variables, retained for post-pass diagnostics.
    pub quantifier_spans: HashMap<InternedString, Span>,
    /// Quantified variables whose predicates may lose checks during pure extraction.
    pub checked_quantifiers: HashSet<InternedString>,
    /// The foreign functions that the harness takes as function pointers, by symbol, with their
    /// name, their address and the location where the harness first takes it (see
    /// `codegen_foreign_fn_pointer`).
    pub clause_foreign_fn_ptrs: Vec<(InternedString, String, Expr, Location)>,
    /// The instance of the function under contract verification whose `modifies` clause the
    /// contract instrumentation enforces in this harness, if any (see `check_contract_instance`).
    pub enforced_contract_instance: Option<Instance>,
}

/// Constructor
impl<'tcx, 'r> GotocCtx<'tcx, 'r> {
    pub fn new(
        tcx: TyCtxt<'tcx>,
        queries: QueryDb,
        machine_model: &MachineModel,
        transformer: &'r mut BodyTransformation,
        kani_functions: &HashMap<KaniFunction, FnDef>,
    ) -> GotocCtx<'tcx, 'r> {
        let fhks = fn_hooks(kani_functions);
        let symbol_table = SymbolTable::new(machine_model.clone());
        let emit_vtable_restrictions = queries.args().emit_vtable_restrictions;
        GotocCtx {
            tcx,
            queries,
            symbol_table,
            hooks: fhks,
            full_crate_name: full_crate_name(tcx),
            global_var_count: 0,
            alloc_map: FxHashMap::default(),
            vtable_ctx: VtableCtx::new(emit_vtable_restrictions),
            current_fn: None,
            type_map: FxHashMap::default(),
            str_literals: FxHashMap::default(),
            global_checks_count: 0,
            unsupported_constructs: FxHashMap::default(),
            concurrent_constructs: FxHashMap::default(),
            transformer,
            has_loop_contracts: false,
            loop_modifies: HashMap::new(),
            current_stmt_loc: Location::none(),
            quantifier_spans: HashMap::new(),
            checked_quantifiers: HashSet::new(),
            clause_foreign_fn_ptrs: vec![],
            enforced_contract_instance: None,
        }
    }

    /// Split a full, owned [GotocCtx<'tcx>] into the [MinimalGotocCtx] needed for recording results,
    /// and any other fields that need to be used separately.
    pub fn split(self) -> (MinimalGotocCtx, SymbolTable) {
        (
            MinimalGotocCtx {
                unsupported_constructs: self.unsupported_constructs,
                concurrent_constructs: self.concurrent_constructs,
                has_loop_contracts: self.has_loop_contracts,
            },
            self.symbol_table,
        )
    }
}

/// Getters
impl<'tcx, 'r> GotocCtx<'tcx, 'r> {
    pub fn current_fn(&self) -> &CurrentFnCtx<'tcx> {
        self.current_fn.as_ref().unwrap()
    }

    pub fn current_fn_mut(&mut self) -> &mut CurrentFnCtx<'tcx> {
        self.current_fn.as_mut().unwrap()
    }
}

/// Generate variables
impl GotocCtx<'_, '_> {
    /// Declare a local variable.
    /// Handles the bookkeeping of:
    /// - creating the symbol
    /// - inserting it into the symbol table
    /// - adding the declaration to the local function
    pub fn declare_variable<T: Into<InternedString>, U: Into<InternedString>>(
        &mut self,
        name: T,
        base_name: U,
        t: Type,
        value: Option<Expr>,
        l: Location,
    ) -> Symbol {
        let sym = Symbol::variable(name, base_name, t, l);
        self.symbol_table.insert(sym.clone());
        self.current_fn_mut().push_onto_block(Stmt::decl(sym.to_expr(), value, l));
        sym
    }

    /// Given a counter `c` a function name `fname, and a prefix `prefix`, generates a new function local variable
    /// It is an error to reuse an existing `c`, `fname` `prefix` tuple.
    fn gen_stack_variable(
        &mut self,
        c: u64,
        fname: &str,
        prefix: &str,
        t: Type,
        loc: Location,
    ) -> Symbol {
        let base_name = format!("{prefix}_{c}");
        let name = format!("{fname}::1::{base_name}");
        let symbol = Symbol::variable(name, base_name, t, loc);
        self.symbol_table.insert(symbol.clone());
        symbol
    }

    /// Generate a new function local variable that can be used as a temporary
    /// in Kani expressions and declare it with the specified (optional) value
    pub fn decl_temp_variable(
        &mut self,
        t: Type,
        value: Option<Expr>,
        loc: Location,
    ) -> (Expr, Stmt) {
        let c = self.current_fn_mut().get_and_incr_counter();
        let var = self.gen_stack_variable(c, &self.current_fn().name(), "temp", t, loc).to_expr();
        let value = value.or_else(|| self.codegen_default_initializer(&var));
        let decl = Stmt::decl(var.clone(), value, loc);
        (var, decl)
    }
}

/// Symbol table related
impl<'tcx, 'r> GotocCtx<'tcx, 'r> {
    /// Ensures that the `name` appears in the Symbol table.
    /// If it doesn't, inserts it using `f`.
    pub fn ensure<
        F: FnOnce(&mut GotocCtx<'tcx, 'r>, InternedString) -> Symbol,
        T: Into<InternedString>,
    >(
        &mut self,
        name: T,
        f: F,
    ) -> &Symbol {
        let name = name.into();
        if !self.symbol_table.contains(name) {
            let sym = f(self, name);
            self.symbol_table.insert(sym);
        }
        self.symbol_table.lookup(name).unwrap()
    }

    /// Ensures that a global variable `name` appears in the Symbol table and is initialized.
    ///
    /// This will add the symbol to the Symbol Table if not inserted yet.
    /// This will register the initialization function if not initialized yet.
    ///   - This case can happen for static variables, since they are declared first.
    pub fn ensure_global_var_init<T, F>(
        &mut self,
        name: T,
        is_file_local: bool,
        is_const: bool,
        t: Type,
        loc: Location,
        init: F,
    ) -> &mut Symbol
    where
        T: Into<InternedString> + Clone + Debug,
        F: Fn(&mut GotocCtx, Symbol) -> Expr,
    {
        let sym = self.ensure_global_var(name.clone(), is_file_local, t, loc);
        sym.set_is_static_const(is_const);
        if matches!(sym.value, SymbolValues::None) {
            // Clone sym so we can use `&mut self`.
            let sym = sym.clone();
            let init_expr = SymbolValues::Expr(init(self, sym));
            // Need to lookup again since symbol table might've changed.
            let sym = self.symbol_table.lookup_mut(name).unwrap();
            sym.value = init_expr;
            sym
        } else {
            self.symbol_table.lookup_mut(name).unwrap()
        }
    }

    /// Ensures that a global variable `name` appears in the Symbol table.
    ///
    /// This will add the symbol to the Symbol Table if not inserted yet.
    pub fn ensure_global_var<T: Into<InternedString> + Clone>(
        &mut self,
        name: T,
        is_file_local: bool,
        t: Type,
        loc: Location,
    ) -> &mut Symbol {
        let sym_name = name.clone().into();
        if !self.symbol_table.contains(sym_name) {
            tracing::debug!(?sym_name, "ensure_global_var insert");
            let sym = Symbol::static_variable(sym_name, sym_name, t, loc)
                .with_is_file_local(is_file_local)
                .with_is_hidden(false);
            self.symbol_table.insert(sym.clone());
        }
        self.symbol_table.lookup_mut(sym_name).unwrap()
    }

    /// Ensures that a struct with name `struct_name` appears in the symbol table.
    /// If it doesn't, inserts it using `f`.
    /// Returns: a struct-tag referencing the inserted struct.
    pub fn ensure_struct<
        T: Into<InternedString>,
        U: Into<InternedString>,
        F: FnOnce(&mut GotocCtx<'tcx, 'r>, InternedString) -> Vec<DatatypeComponent>,
    >(
        &mut self,
        struct_name: T,
        pretty_name: U,
        f: F,
    ) -> Type {
        let struct_name = struct_name.into();

        assert!(!struct_name.starts_with("tag-"));
        if !self.symbol_table.contains(aggr_tag(struct_name)) {
            let pretty_name = pretty_name.into();
            // Prevent recursion by inserting an incomplete value.
            self.symbol_table.insert(Symbol::incomplete_struct(struct_name, pretty_name));
            let components = f(self, struct_name);
            let struct_name: InternedString = struct_name;
            let sym = Symbol::struct_type(struct_name, pretty_name, components);
            self.symbol_table.replace_with_completion(sym);
        }
        Type::struct_tag(struct_name)
    }

    /// Ensures that a union with name `union_name` appears in the symbol table.
    /// If it doesn't, inserts it using `f`.
    /// Returns: a union-tag referencing the inserted struct.
    pub fn ensure_union<
        T: Into<InternedString>,
        U: Into<InternedString>,
        F: FnOnce(&mut GotocCtx<'tcx, 'r>, InternedString) -> Vec<DatatypeComponent>,
    >(
        &mut self,
        union_name: T,
        pretty_name: U,
        f: F,
    ) -> Type {
        let union_name = union_name.into();
        let pretty_name = pretty_name.into();
        assert!(!union_name.starts_with("tag-"));
        if !self.symbol_table.contains(aggr_tag(union_name)) {
            // Prevent recursion by inserting an incomplete value.
            self.symbol_table.insert(Symbol::incomplete_union(union_name, pretty_name));
            let components = f(self, union_name);
            let sym = Symbol::union_type(union_name, pretty_name, components);
            self.symbol_table.replace_with_completion(sym);
        }
        Type::union_tag(union_name)
    }
}

/// Pure Expression Inlining
///
/// Inline function calls within an expression tree, producing a pure (side-effect-free)
/// expression. Unlike `inline_function_calls_in_expr` which wraps inlined bodies in
/// `StatementExpression` nodes, this produces expressions using only `If` (ternary),
/// `BinOp`, `UnOp`, etc. — no statements, no gotos, no labels.
///
/// **Soundness note**: When flattening `StatementExpression` nodes (e.g., from checked
/// arithmetic), runtime checks (Assert/Assume for overflow, division by zero) are dropped.
/// Users must ensure arithmetic in quantifier predicates cannot overflow or divide by zero.
///
/// TODO(#4567): Remove `#[allow(dead_code)]` when used by quantifier-pure-expressions branch.
#[allow(dead_code)]
impl GotocCtx<'_, '_> {
    /// Inline all function calls in `expr` as pure expressions.
    /// Prefer `inline_as_pure_expr_toplevel` for the public entry point.
    #[allow(clippy::collapsible_if, clippy::cmp_owned)]
    fn inline_as_pure_expr(&self, expr: &Expr, visited: &mut HashSet<InternedString>) -> Expr {
        match expr.value() {
            ExprValue::FunctionCall { function, arguments } => {
                if let ExprValue::Symbol { identifier } = function.value() {
                    self.inline_call_as_pure_expr(identifier, arguments, expr, visited)
                } else {
                    expr.clone()
                }
            }
            ExprValue::BinOp { op, lhs, rhs } => self
                .inline_as_pure_expr(lhs, visited)
                .binop(*op, self.inline_as_pure_expr(rhs, visited)),
            ExprValue::UnOp { op, e } => {
                let inlined = self.inline_as_pure_expr(e, visited);
                match op {
                    UnaryOperator::Not => inlined.not(),
                    UnaryOperator::Bitnot => inlined.bitnot(),
                    UnaryOperator::UnaryMinus => inlined.neg(),
                    other => {
                        tracing::warn!(
                            ?other,
                            "Unknown UnaryOperator in pure inliner, preserving original"
                        );
                        expr.clone()
                    }
                }
            }
            ExprValue::Typecast(e) => {
                self.inline_as_pure_expr(e, visited).cast_to(expr.typ().clone())
            }
            ExprValue::If { c, t, e } => self.inline_as_pure_expr(c, visited).ternary(
                self.inline_as_pure_expr(t, visited),
                self.inline_as_pure_expr(e, visited),
            ),
            ExprValue::Index { array, index } => self
                .inline_as_pure_expr(array, visited)
                .index(self.inline_as_pure_expr(index, visited)),
            ExprValue::Member { lhs, field } => {
                let inlined_lhs = self.inline_as_pure_expr(lhs, visited);
                // If the inlined lhs is a Struct literal, extract the field directly
                // by numeric index (e.g., field "0" → values[0]).
                if let ExprValue::Struct { values } = inlined_lhs.value() {
                    if let Ok(idx) = field.to_string().parse::<usize>() {
                        if idx < values.len() {
                            return self.inline_as_pure_expr(&values[idx], visited);
                        }
                    }
                }
                // Member(OverflowResultOp(a,b), "result") → Op(a,b)
                // Simplifies checked arithmetic to plain arithmetic for quantifier bodies.
                if *field == "result" {
                    if let ExprValue::BinOp { op, lhs: a, rhs: b } = inlined_lhs.value() {
                        use cbmc::goto_program::BinaryOperator::*;
                        let simple = match op {
                            OverflowResultPlus => Some(Plus),
                            OverflowResultMinus => Some(Minus),
                            OverflowResultMult => Some(Mult),
                            _ => None,
                        };
                        if let Some(sop) = simple {
                            return self
                                .inline_as_pure_expr(a, visited)
                                .binop(sop, self.inline_as_pure_expr(b, visited));
                        }
                    }
                }
                inlined_lhs.member(*field, &self.symbol_table)
            }
            ExprValue::Dereference(e) => self.inline_as_pure_expr(e, visited).dereference(),
            ExprValue::AddressOf(e) => Expr::address_of(self.inline_as_pure_expr(e, visited)),
            ExprValue::Forall { variable, domain } => Expr::forall_expr(
                Type::Bool,
                variable.clone(),
                self.inline_as_pure_expr(domain, visited),
            ),
            ExprValue::Exists { variable, domain } => Expr::exists_expr(
                Type::Bool,
                variable.clone(),
                self.inline_as_pure_expr(domain, visited),
            ),
            ExprValue::StatementExpression { statements, .. } => {
                // Flatten StatementExpression by collecting intermediate variable
                // assignments and substituting them into the final expression.
                // This handles checked arithmetic patterns like:
                //   { let temp = overflow_result_plus(a, b); (temp.result, temp.overflowed) }
                let mut assignments: HashMap<InternedString, Expr> = HashMap::new();
                let mut final_expr = None;
                for stmt in statements.iter() {
                    match stmt.body() {
                        StmtBody::Decl { lhs, value: Some(val) } => {
                            if let ExprValue::Symbol { identifier } = lhs.value() {
                                assignments.insert(*identifier, val.clone());
                            }
                        }
                        StmtBody::Expression(e) => {
                            final_expr = Some(e.clone());
                        }
                        _ => {
                            // Dropping Assert/Assume statements (overflow/div-by-zero
                            // checks) from quantifier bodies. These cannot be
                            // represented as pure expressions.
                            tracing::debug!(
                                "Dropping checked arithmetic guard in quantifier body. \
                                 Overflow and division-by-zero checks are not enforced \
                                 inside quantifier predicates."
                            );
                        }
                    }
                }
                if let Some(mut expr) = final_expr {
                    // Resolve intermediate variables.
                    // Capped at assignments.len() + 1 to guard against cycles.
                    for _ in 0..=assignments.len() {
                        let mut changed = false;
                        for (sym, rhs) in assignments.iter() {
                            let (new_expr, did_change) = expr.substitute_symbol(sym, rhs);
                            expr = new_expr;
                            changed |= did_change;
                        }
                        if !changed {
                            break;
                        }
                    }
                    // After resolution, extract just the "result" field from
                    // overflow-checked operations. The pattern is:
                    //   Member(Struct([Member(overflow_op, "result"), ...]), "0")
                    // Simplify to just the arithmetic result.
                    let simplified = simplify_overflow_result(&expr);
                    self.inline_as_pure_expr(&simplified, visited)
                } else {
                    expr.clone()
                }
            }
            _ => expr.clone(),
        }
    }

    /// Public entry point for pure expression inlining.
    pub fn inline_as_pure_expr_toplevel(&self, expr: &Expr) -> Expr {
        self.inline_as_pure_expr(expr, &mut HashSet::new())
    }

    /// Inline a single function call as a pure expression.
    /// Returns the original expression unchanged if the function cannot be inlined
    /// (recursive, no body, non-symbol return).
    fn inline_call_as_pure_expr(
        &self,
        fn_id: &InternedString,
        arguments: &[Expr],
        original_expr: &Expr,
        visited: &mut HashSet<InternedString>,
    ) -> Expr {
        if visited.contains(fn_id) {
            tracing::warn!(%fn_id, "Recursive function in quantifier body, cannot inline as pure expression");
            return original_expr.clone();
        }

        // Lower known pointer arithmetic intrinsics directly to CBMC expressions.
        // These intrinsics have no GOTO body to inline, so we handle them specially.
        // We check that the function name contains a pointer-type path segment to
        // avoid false-positives on user-defined functions with similar names.
        //
        // CBMC's pointer Plus scales the offset by the pointee size. So:
        // - For element-offset variants (wrapping_add, wrapping_sub, wrapping_offset),
        //   we apply Plus directly on the original pointer type (count is in elements of T).
        // - For byte-offset variants (wrapping_byte_offset, wrapping_byte_add,
        //   wrapping_byte_sub), we first cast the pointer to `*u8` so Plus scales by 1.
        // - Sub variants negate the offset before adding.
        //
        // TODO: Replace name-based heuristic with a proper intrinsic registry
        // (e.g., matching on DefId or a dedicated KaniIntrinsic enum) for
        // robustness against mangling variations.
        let fn_name = fn_id.to_string();
        let is_ptr_fn = fn_name.contains("::ptr::") || fn_name.contains("const_ptr");
        let ptr_op = if is_ptr_fn {
            if fn_name.contains("wrapping_byte_offset") || fn_name.contains("wrapping_byte_add") {
                Some((/*is_byte*/ true, /*is_sub*/ false))
            } else if fn_name.contains("wrapping_byte_sub") {
                Some((true, true))
            } else if fn_name.contains("wrapping_add") || fn_name.contains("wrapping_offset") {
                Some((false, false))
            } else if fn_name.contains("wrapping_sub") {
                Some((false, true))
            } else {
                None
            }
        } else {
            None
        };
        if let Some((is_byte, is_sub)) = ptr_op
            && arguments.len() >= 2
            && arguments[0].typ().is_pointer()
        {
            let original_ptr_typ = arguments[0].typ().clone();
            let ptr = self.inline_as_pure_expr(&arguments[0], visited);
            let offset = self.inline_as_pure_expr(&arguments[1], visited);
            let offset = if is_sub { offset.neg() } else { offset };
            // For byte-offset variants, cast the pointer to `*u8` so CBMC's Plus
            // scales the offset by 1 byte (matching the Rust semantics that
            // first casts `self.cast::<u8>()`), then cast the result back to the
            // original pointer type so the surrounding expression sees the
            // expected type.
            let base = if is_byte { ptr.cast_to(Type::unsigned_int(8).to_pointer()) } else { ptr };
            let result = base.plus(offset);
            return if is_byte { result.cast_to(original_ptr_typ) } else { result };
        }

        let function_body = self.symbol_table.lookup(*fn_id).and_then(|sym| match &sym.value {
            SymbolValues::Stmt(stmt) => Some(stmt.clone()),
            _ => None,
        });

        let Some(body) = function_body else {
            return original_expr.clone();
        };

        visited.insert(*fn_id);

        let mut assignments: HashMap<InternedString, Expr> = HashMap::new();
        Self::collect_assignments_from_stmt(&body, &mut assignments);

        let return_sym = Self::find_return_symbol_in_stmt(&body);
        let Some(ret_sym) = return_sym else {
            tracing::debug!(%fn_id, "No return symbol found, cannot inline as pure expression");
            visited.remove(fn_id);
            return original_expr.clone();
        };

        let Some(ret_expr) = assignments.remove(&ret_sym) else {
            visited.remove(fn_id);
            return original_expr.clone();
        };

        let resolved = Self::resolve_intermediates_iterative(ret_expr, &assignments);
        let flattened = self.inline_as_pure_expr(&resolved, visited);

        let result = if let Some(params) = self.symbol_table.lookup_parameters(*fn_id) {
            let mut expr = flattened;
            for (param, arg) in params.iter().zip(arguments.iter()) {
                expr = expr.substitute_symbol(param, arg).0;
            }
            expr
        } else {
            flattened
        };

        visited.remove(fn_id);
        result
    }

    /// Collect all assignments (symbol = expr) from a statement tree.
    /// Note: for variables assigned multiple times (e.g., in if/else branches),
    /// only the last assignment is kept. This is a known limitation — functions
    /// with control-flow-dependent assignments cannot be fully inlined as pure
    /// expressions.
    fn collect_assignments_from_stmt(stmt: &Stmt, map: &mut HashMap<InternedString, Expr>) {
        match stmt.body() {
            StmtBody::Assign { lhs, rhs } => {
                if let ExprValue::Symbol { identifier } = lhs.value() {
                    if map.contains_key(identifier) {
                        tracing::debug!(
                            %identifier,
                            "Multiple assignments to same variable in function body; \
                             last-write-wins may produce incorrect pure expression"
                        );
                    }
                    map.insert(*identifier, rhs.clone());
                }
            }
            StmtBody::Block(stmts) => {
                for s in stmts {
                    Self::collect_assignments_from_stmt(s, map);
                }
            }
            StmtBody::Label { body, .. } => Self::collect_assignments_from_stmt(body, map),
            _ => {}
        }
    }

    /// Find the symbol identifier returned by a Return statement.
    /// Returns None (with a debug diagnostic) if the return is a direct expression
    /// rather than a symbol reference.
    fn find_return_symbol_in_stmt(stmt: &Stmt) -> Option<InternedString> {
        match stmt.body() {
            StmtBody::Return(Some(expr)) => {
                if let ExprValue::Symbol { identifier } = expr.value() {
                    Some(*identifier)
                } else {
                    tracing::debug!(
                        ?expr,
                        "Return expression is not a symbol, cannot inline as pure expression"
                    );
                    None
                }
            }
            StmtBody::Block(stmts) => {
                for s in stmts {
                    if let Some(sym) = Self::find_return_symbol_in_stmt(s) {
                        return Some(sym);
                    }
                }
                None
            }
            StmtBody::Label { body, .. } => Self::find_return_symbol_in_stmt(body),
            _ => None,
        }
    }

    /// Iteratively resolve intermediate variables in an expression.
    /// Uses the `changed` flag from `substitute_symbol` for reliable change detection.
    fn resolve_intermediates_iterative(
        mut expr: Expr,
        assignments: &HashMap<InternedString, Expr>,
    ) -> Expr {
        for _ in 0..assignments.len() + 1 {
            let mut any_changed = false;
            for (sym, rhs) in assignments {
                let (new_expr, changed) = expr.substitute_symbol(sym, rhs);
                expr = new_expr;
                any_changed |= changed;
            }
            if !any_changed {
                break;
            }
        }
        expr
    }
}

/// Quantifiers Related
impl GotocCtx<'_, '_> {
    /// Find all quantifier expressions and recursively inline functions in the quantifier bodies.
    /// We inline all the function calls in quantifier expressions because CBMC accept only
    /// statement expressiont without function calls in quantifier expressions:
    /// see https://github.com/diffblue/cbmc/pull/8605 for detail.
    pub fn handle_quantifiers(&mut self) {
        // Store the found quantifiers and the inlined results.
        let mut to_modify: BTreeMap<InternedString, SymbolValues> = BTreeMap::new();
        let mut suffix_count: u16 = 0;
        for (key, symbol) in self.symbol_table.iter() {
            if let SymbolValues::Stmt(stmt) = &symbol.value
                && let Some(new_stmt) = self.handle_quantifiers_in_stmt(stmt, &mut suffix_count)
            {
                to_modify.insert(*key, SymbolValues::Stmt(new_stmt));
            }
        }

        // Update the found quantifiers with the inlined results.
        for (key, symbol_value) in to_modify {
            self.symbol_table.lookup_mut(key).unwrap().update(symbol_value);
        }
    }

    /// Find all quantifier expressions in `stmt` and recursively inline functions.
    /// Returns a new [Stmt] if something has been changed (e.g. by inlining), or [None] if it should remain the same.
    fn handle_quantifiers_in_stmt(&self, stmt: &Stmt, suffix_count: &mut u16) -> Option<Stmt> {
        match &stmt.body() {
            // According to the hook handling for quantifiers, quantifier expressions must be of form
            // lhs = typecast(qex, c_bool)
            // where qex is either a forall-expression or an exists-expression.
            StmtBody::Assign { lhs, rhs } => {
                let new_rhs = match &rhs.value() {
                    ExprValue::Typecast(quantified_expr) => match &quantified_expr.value() {
                        ExprValue::Forall { variable, domain } => {
                            let span = self.quantifier_span(variable);
                            // We store the function symbols we have inlined to avoid recursion.
                            let mut visited_func_symbols: HashSet<InternedString> = HashSet::new();
                            // We count the number of function that we have inlined, and use the count to
                            // make inlined labeled unique.
                            //let mut suffix_count: u16 = 0;

                            let end_stmt = Stmt::code_expression(
                                self.inline_function_calls_in_expr(
                                    domain,
                                    &mut visited_func_symbols,
                                    suffix_count,
                                    span,
                                )
                                .unwrap(),
                                *domain.location(),
                            );

                            // Make the result a statement expression.
                            let res = Expr::forall_expr(
                                Type::Bool,
                                variable.clone(),
                                Expr::statement_expression(
                                    vec![Stmt::skip(*domain.location()), end_stmt],
                                    Type::Bool,
                                    *domain.location(),
                                ),
                            );
                            res.cast_to(Type::CInteger(CIntType::Bool))
                        }
                        ExprValue::Exists { variable, domain } => {
                            let span = self.quantifier_span(variable);
                            // We store the function symbols we have inlined to avoid recursion.
                            let mut visited_func_symbols: HashSet<InternedString> = HashSet::new();
                            // We count the number of function that we have inlined, and use the count to
                            // make inlined labeled unique.
                            let mut suffix_count = 0;

                            let end_stmt = Stmt::code_expression(
                                self.inline_function_calls_in_expr(
                                    domain,
                                    &mut visited_func_symbols,
                                    &mut suffix_count,
                                    span,
                                )
                                .unwrap(),
                                *domain.location(),
                            );

                            // Make the result a statement expression.
                            let res = Expr::exists_expr(
                                Type::Bool,
                                variable.clone(),
                                Expr::statement_expression(
                                    vec![Stmt::skip(*domain.location()), end_stmt],
                                    Type::Bool,
                                    *domain.location(),
                                ),
                            );
                            res.cast_to(Type::CInteger(CIntType::Bool))
                        }
                        _ => return None,
                    },
                    _ => return None,
                };
                Some(Stmt::assign(lhs.clone(), new_rhs, *stmt.location()))
            }
            // Recursively find quantifier expressions.
            StmtBody::Block(old_stmts) => {
                let mut replaced_sub_stmts: FxHashMap<usize, Stmt> = FxHashMap::default();

                // For each block, add it and its index to the map if it should be replaced.
                for (i, stmt) in old_stmts.iter().enumerate() {
                    if let Some(new_stmt) = self.handle_quantifiers_in_stmt(stmt, suffix_count) {
                        replaced_sub_stmts.insert(i, new_stmt);
                    }
                }

                if replaced_sub_stmts.is_empty() {
                    // We can skip doing anything if none of the blocks have to be replaced.
                    None
                } else {
                    // Take the replacement block if replaced, otherwise just clone the old value.
                    Some(Stmt::block(
                        old_stmts
                            .iter()
                            .enumerate()
                            .map(|(i, old_stmt)| {
                                replaced_sub_stmts.remove(&i).unwrap_or_else(|| old_stmt.clone())
                            })
                            .collect(),
                        *stmt.location(),
                    ))
                }
            }
            StmtBody::Label { label, body } => {
                Some(self.handle_quantifiers_in_stmt(body, suffix_count)?.with_label(*label))
            }
            _ => None,
        }
    }

    /// Count and return the number of return statements in `stmt`.
    fn count_return_stmts(stmt: &Stmt) -> usize {
        match stmt.body() {
            StmtBody::Return(_) => 1,
            StmtBody::Block(stmts) => stmts.iter().map(Self::count_return_stmts).sum(),
            StmtBody::Label { label: _, body } => Self::count_return_stmts(body),
            _ => 0,
        }
    }

    /// Rewrite return statements in `stmt` with a goto statement to `end_label`.
    /// It also stores the return symbol in `return_symbol`.
    /// When inlining the function body of some function foo
    ///     fn foo(params) {
    ///         body;
    ///         return res; // ** rewrite this statement
    ///     }
    /// with the statement expression
    ///     {
    ///         DECL    params
    ///         ASSIGN  params = args
    ///         inline(body)
    ///         GOTO    end_label // ** to this statement
    ///         end_label:
    ///         EXPRESSION  res
    ///     },
    /// this function rewrites all return statements
    /// into a goto statement to `end_label`
    fn rewrite_return_stmt_with_goto(
        stmt: &Stmt,
        return_symbol: &mut Option<Expr>,
        end_label: &InternedString,
    ) -> Stmt {
        match stmt.body() {
            StmtBody::Return(Some(expr)) => {
                if let ExprValue::Symbol { identifier } = expr.value() {
                    *return_symbol = Some(Expr::symbol_expression(*identifier, expr.typ().clone()));
                    Stmt::goto(*end_label, *stmt.location())
                } else {
                    panic!("Expected symbol expression in return statement");
                }
            }
            StmtBody::Block(stmts) => Stmt::block(
                stmts
                    .iter()
                    .map(|s| Self::rewrite_return_stmt_with_goto(s, return_symbol, end_label))
                    .collect(),
                *stmt.location(),
            ),
            StmtBody::Label { label, body } => {
                Self::rewrite_return_stmt_with_goto(body, return_symbol, end_label)
                    .with_label(*label)
            }
            _ => stmt.clone(),
        }
    }

    /// Append a given suffix to all labels and goto destinations in `stmt`.
    fn append_suffix_to_stmt(stmt: &Stmt, suffix: &str) -> Stmt {
        match stmt.body() {
            StmtBody::Label { label, body } => {
                let new_label = format!("{label}{suffix}");
                Self::append_suffix_to_stmt(body, suffix).with_label(new_label)
            }
            StmtBody::Goto { dest, .. } => {
                let new_target = format!("{dest}{suffix}");
                Stmt::goto(new_target, *stmt.location())
            }
            StmtBody::Block(stmts) => Stmt::block(
                stmts.iter().map(|s| Self::append_suffix_to_stmt(s, suffix)).collect(),
                *stmt.location(),
            ),
            StmtBody::Ifthenelse { i, t, e } => Stmt::if_then_else(
                i.clone(),
                Self::append_suffix_to_stmt(t, suffix),
                e.clone().map(|s| Self::append_suffix_to_stmt(&s, suffix)),
                *stmt.location(),
            ),
            StmtBody::Switch { control, cases, default } => {
                // Append the suffix to each case
                let new_cases: Vec<_> = cases
                    .iter()
                    .map(|case| {
                        let new_body = Self::append_suffix_to_stmt(case.body(), suffix);
                        SwitchCase::new(case.case().clone(), new_body)
                    })
                    .collect();

                // Append the suffix to the default case, if it exists
                let new_default =
                    default.as_ref().map(|stmt| Self::append_suffix_to_stmt(stmt, suffix));

                // Construct the new switch statement
                Stmt::switch(control.clone(), new_cases, new_default, *stmt.location())
            }
            StmtBody::While { .. } | StmtBody::For { .. } => {
                unimplemented!()
            }
            _ => stmt.clone(),
        }
    }

    fn quantifier_span(&self, variable: &Expr) -> Span {
        if let ExprValue::Symbol { identifier } = variable.value() {
            self.quantifier_spans.get(identifier).copied().unwrap_or(rustc_span::DUMMY_SP)
        } else {
            rustc_span::DUMMY_SP
        }
    }

    fn quantifier_error(&self, span: Span, message: String) -> ! {
        self.tcx.dcx().span_err(span, message);
        self.tcx.dcx().abort_if_errors();
        unreachable!("rustc should have aborted after the quantifier error")
    }

    /// Recursively inline all function calls in `expr`.
    /// `visited_func_symbols` contain all function symbols in the stack.
    /// `suffix_count` is used to make inlined labels unique.
    fn inline_function_calls_in_expr(
        &self,
        expr: &Expr,
        visited_func_symbols: &mut HashSet<InternedString>,
        suffix_count: &mut u16,
        span: Span,
    ) -> Option<Expr> {
        match &expr.value() {
            // For function call expression, we find the function symbol and function body from the
            // symbol table for inlining.
            ExprValue::FunctionCall { function, arguments } => {
                if let ExprValue::Symbol { identifier } = &function.value() {
                    // Check if the function symbol exists in the symbol table
                    if let Some(function_body) =
                        self.symbol_table.lookup(*identifier).and_then(|sym| match &sym.value {
                            SymbolValues::Stmt(stmt) => Some(stmt),
                            _ => None,
                        })
                    {
                        // For function calls to foo(args) where the definition of foo is
                        // fn foo(params) {
                        //      body;
                        //      return res;
                        // }
                        // The inlining result will be a statement expression
                        // {
                        //  DECL    params
                        //  ASSIGN  params = args
                        //  inline(body)
                        //  GOTO    end_label
                        //  end_label:
                        //  EXPRESSION  res
                        // }
                        // where res is the end expression of the statement expression.

                        // Keep suffix unique in difference inlining.
                        *suffix_count += 1;

                        // Use call stacks to avoid recursion.
                        assert!(
                            !visited_func_symbols.contains(identifier),
                            "Detected recursions in the usage of quantifiers."
                        );
                        visited_func_symbols.insert(*identifier);

                        // All callee bodies are available here, including inline(never) helpers.
                        if !self.queries.args().ub_check.is_empty()
                            && has_quantifier_safety_check(function_body)
                        {
                            self.quantifier_error(span, QUANTIFIER_SAFETY_CHECK_ERROR.to_owned());
                        }

                        let inlined_body: &Stmt = function_body;
                        let mut stmts_of_inlined_body: Vec<Stmt> =
                            inlined_body.get_stmts().unwrap().clone();

                        // Substitute parameters with arguments in the function body.
                        if let Some(parameters) = self.symbol_table.lookup_parameters(*identifier) {
                            // Create decl statements of parameters.
                            let mut param_decls: Vec<Stmt> = parameters
                                .iter()
                                .zip(arguments.iter())
                                .map(|(param, arg)| {
                                    Stmt::decl(
                                        Expr::symbol_expression(*param, arg.typ().clone()),
                                        None,
                                        *arg.location(),
                                    )
                                })
                                .collect();

                            // Create assignment statements from arguments to parameters.
                            let mut param_assigs: Vec<Stmt> = parameters
                                .iter()
                                .zip(arguments.iter())
                                .map(|(param, arg)| {
                                    Stmt::assign(
                                        Expr::symbol_expression(*param, arg.typ().clone()),
                                        arg.clone(),
                                        *arg.location(),
                                    )
                                })
                                .collect();

                            // Prepend the assignments to stmts_of_inlined_body
                            param_decls.append(&mut param_assigs);
                            param_decls.append(&mut stmts_of_inlined_body);
                            stmts_of_inlined_body = param_decls;
                        }

                        let count_return: usize = stmts_of_inlined_body
                            .clone()
                            .iter()
                            .map(|stmt: &Stmt| Self::count_return_stmts(stmt))
                            .sum();
                        // The function is a void function, we safely ignore it.
                        if count_return == 0 {
                            return None;
                        }
                        // For simplicity, we currently only handle cases with one return statement.
                        assert_eq!(count_return, 1);

                        // Make labels in the inlined body unique.
                        let suffix = format!("_{suffix_count}");
                        stmts_of_inlined_body = stmts_of_inlined_body
                            .iter()
                            .map(|stmt| Self::append_suffix_to_stmt(stmt, &suffix))
                            .collect();

                        // Replace all return stmts with symbol expressions.
                        let end_label: InternedString =
                            format!("KANI_quantifier_end{suffix}").into();
                        let mut end_stmt = None;
                        stmts_of_inlined_body = stmts_of_inlined_body
                            .iter()
                            .map(|stmt| {
                                Self::rewrite_return_stmt_with_goto(stmt, &mut end_stmt, &end_label)
                            })
                            .collect();
                        stmts_of_inlined_body
                            .push(Stmt::skip(*expr.location()).with_label(end_label));
                        stmts_of_inlined_body
                            .push(Stmt::code_expression(end_stmt.unwrap(), *expr.location()));

                        // Recursively inline function calls in the function body.
                        let res = self.inline_function_calls_in_expr(
                            &Expr::statement_expression(
                                stmts_of_inlined_body,
                                expr.typ().clone(),
                                *expr.location(),
                            ),
                            visited_func_symbols,
                            suffix_count,
                            span,
                        );

                        visited_func_symbols.remove(identifier);

                        return res;
                    } else {
                        let name = self
                            .symbol_table
                            .lookup(*identifier)
                            .and_then(|symbol| symbol.pretty_name)
                            .unwrap_or(*identifier);
                        self.quantifier_error(span, format!(
                            "cannot inline a call to `{name}` in a quantifier predicate: no GOTO body is available"
                        ));
                    }
                } else {
                    self.quantifier_error(
                        span,
                        "cannot inline an indirect function call in a quantifier predicate".into(),
                    );
                }
            }
            // Recursively inline function calls in ops.
            ExprValue::BinOp { op, lhs, rhs } => {
                return Some(
                    self.inline_function_calls_in_expr(
                        lhs,
                        visited_func_symbols,
                        suffix_count,
                        span,
                    )
                    .unwrap()
                    .binop(
                        *op,
                        self.inline_function_calls_in_expr(
                            rhs,
                            visited_func_symbols,
                            suffix_count,
                            span,
                        )
                        .unwrap(),
                    ),
                );
            }
            ExprValue::StatementExpression { statements, location: _ } => {
                let inlined_stmts: Vec<Stmt> = statements
                    .iter()
                    .filter_map(|stmt| {
                        self.inline_function_calls_in_stmt(
                            stmt,
                            visited_func_symbols,
                            suffix_count,
                            span,
                        )
                    })
                    .collect();
                return Some(Expr::statement_expression(
                    inlined_stmts,
                    expr.typ().clone(),
                    *expr.location(),
                ));
            }
            _ => {}
        }
        Some(expr.clone())
    }

    /// Recursively inline all function calls in `stmt`.
    /// `visited_func_symbols` contain all function symbols in the stack.
    /// `suffix_count` is used to make inlined labels unique.
    fn inline_function_calls_in_stmt(
        &self,
        stmt: &Stmt,
        visited_func_symbols: &mut HashSet<InternedString>,
        suffix_count: &mut u16,
        span: Span,
    ) -> Option<Stmt> {
        match stmt.body() {
            StmtBody::Expression(expr) => self
                .inline_function_calls_in_expr(expr, visited_func_symbols, suffix_count, span)
                .map(|inlined_expr| Stmt::code_expression(inlined_expr, *expr.location())),
            StmtBody::Assign { lhs, rhs } => self
                .inline_function_calls_in_expr(rhs, visited_func_symbols, suffix_count, span)
                .map(|inlined_rhs| Stmt::assign(lhs.clone(), inlined_rhs, *stmt.location())),
            StmtBody::Block(stmts) => {
                let inlined_block = stmts
                    .iter()
                    .filter_map(|s| {
                        self.inline_function_calls_in_stmt(
                            s,
                            visited_func_symbols,
                            suffix_count,
                            span,
                        )
                    })
                    .collect();
                Some(Stmt::block(inlined_block, *stmt.location()))
            }
            StmtBody::Label { label, body } => {
                match self.inline_function_calls_in_stmt(
                    body,
                    visited_func_symbols,
                    suffix_count,
                    span,
                ) {
                    None => Some(Stmt::skip(*stmt.location()).with_label(*label)),
                    Some(inlined_body) => Some(inlined_body.with_label(*label)),
                }
            }
            StmtBody::Switch { control, cases, default } => {
                // Inline function calls in the discriminant expression
                let inlined_control = self
                    .inline_function_calls_in_expr(
                        control,
                        visited_func_symbols,
                        suffix_count,
                        span,
                    )
                    .unwrap_or_else(|| control.clone());

                // Inline function calls in each case
                let inlined_cases: Vec<_> = cases
                    .iter()
                    .map(|sc| {
                        let inlined_stmt = self
                            .inline_function_calls_in_stmt(
                                sc.body(),
                                visited_func_symbols,
                                suffix_count,
                                span,
                            )
                            .unwrap_or_else(|| sc.body().clone());
                        SwitchCase::new(sc.case().clone(), inlined_stmt)
                    })
                    .collect();

                // Inline function calls in the default case, if it exists
                let inlined_default = default.as_ref().map(|stmt| {
                    self.inline_function_calls_in_stmt(
                        stmt,
                        visited_func_symbols,
                        suffix_count,
                        span,
                    )
                    .unwrap_or_else(|| stmt.clone())
                });

                // Construct the new switch statement
                Some(Stmt::switch(
                    inlined_control,
                    inlined_cases,
                    inlined_default,
                    *stmt.location(),
                ))
            }
            StmtBody::While { .. } | StmtBody::For { .. } => {
                unimplemented!()
            }
            _ => Some(stmt.clone()),
        }
    }
}

/// Mutators
impl GotocCtx<'_, '_> {
    pub fn set_current_fn(&mut self, instance: Instance, body: &Body) {
        self.current_fn = Some(CurrentFnCtx::new(instance, self, body));
    }

    pub fn reset_current_fn(&mut self) {
        self.current_fn = None;
    }

    pub fn next_global_name(&mut self) -> String {
        let c = self.global_var_count;
        self.global_var_count += 1;
        format!("{}::global::{c}::", self.full_crate_name())
    }

    pub fn next_check_id(&mut self) -> String {
        // check id is KANI_CHECK_ID_<crate_name>_<counter>
        let c = self.global_checks_count;
        self.global_checks_count += 1;
        format!("KANI_CHECK_ID_{}_{c}", self.full_crate_name)
    }
}

impl<'tcx> LayoutOfHelpers<'tcx> for GotocCtx<'tcx, '_> {
    type LayoutOfResult = TyAndLayout<'tcx>;

    #[inline]
    fn handle_layout_err(&self, err: LayoutError<'tcx>, span: Span, ty: Ty<'tcx>) -> ! {
        // Handle SizeOverflow errors gracefully instead of causing an ICE
        if let LayoutError::SizeOverflow(_) = err {
            self.tcx
                .dcx()
                .struct_span_err(
                    span,
                    format!("values of the type `{}` are too big for the target architecture", ty),
                )
                .emit();
            self.tcx.dcx().abort_if_errors();
            unreachable!()
        } else {
            span_bug!(span, "failed to get layout for `{}`: {}", ty, err)
        }
    }
}

impl<'tcx> HasTypingEnv<'tcx> for GotocCtx<'tcx, '_> {
    fn typing_env(&self) -> ty::TypingEnv<'tcx> {
        ty::TypingEnv::fully_monomorphized()
    }
}

impl<'tcx> HasTyCtxt<'tcx> for GotocCtx<'tcx, '_> {
    fn tcx(&self) -> TyCtxt<'tcx> {
        self.tcx
    }
}

impl HasDataLayout for GotocCtx<'_, '_> {
    fn data_layout(&self) -> &TargetDataLayout {
        self.tcx.data_layout()
    }
}

impl<'tcx> GotocCtx<'tcx, '_> {
    /// Report a compilation error at `span`, as rustc does, if values of type `ty` are too big
    /// for the target architecture (https://github.com/model-checking/kani/issues/4840).
    ///
    /// Other layout errors are left to the code that needs the layout.
    pub fn check_size_overflow(&self, ty: rustc_public::ty::Ty, span: rustc_public::ty::Span) {
        let ty = rustc_internal::internal(self.tcx, ty);
        if let Err(err @ LayoutError::SizeOverflow(_)) =
            self.tcx.layout_of(self.typing_env().as_query_input(ty))
        {
            self.handle_layout_err(*err, rustc_internal::internal(self.tcx, span), ty)
        }
    }

    /// The ABI of `instance`.
    ///
    /// If a type is too big for the target architecture, e.g. the state of an `async fn` with a
    /// huge local, rustc cannot compute the ABI. Report a compilation error then, as rustc does
    /// (https://github.com/model-checking/kani/issues/4842).
    pub fn fn_abi_stable(&self, instance: Instance) -> rustc_public::abi::FnAbi {
        instance.fn_abi().unwrap_or_else(|err| {
            // `rustc_public` only gives the message of the error, so ask rustc again: this reports
            // the error, at the definition of `instance`.
            let internal = rustc_internal::internal(self.tcx, instance);
            let _ = self.fn_abi_of_instance(internal, ty::List::empty());
            unreachable!("rustc computes the ABI that `rustc_public` failed to compute: {err}")
        })
    }

    /// Whether `instance` is a variadic function Kani cannot model, c.f.
    /// [crate::kani_middle::is_unsupported_variadic].
    pub fn is_unsupported_variadic(&self, instance: Instance) -> bool {
        crate::kani_middle::is_unsupported_variadic(self.tcx, instance)
    }

    /// The same check for a call through a function pointer, c.f.
    /// [crate::kani_middle::is_unsupported_variadic_fn_ptr].
    pub fn is_unsupported_variadic_fn_ptr(&self, fn_sig: PolyFnSig) -> bool {
        crate::kani_middle::is_unsupported_variadic_fn_ptr(self.tcx, fn_sig)
    }
}

/// Implement error handling for extracting function ABI information.
impl<'tcx> FnAbiOfHelpers<'tcx> for GotocCtx<'tcx, '_> {
    type FnAbiOfResult = &'tcx FnAbi<'tcx, Ty<'tcx>>;

    #[inline]
    fn handle_fn_abi_err(
        &self,
        err: FnAbiError<'tcx>,
        span: Span,
        fn_abi_request: FnAbiRequest<'tcx>,
    ) -> ! {
        if let FnAbiError::Layout(LayoutError::SizeOverflow(_)) = err {
            self.tcx.dcx().emit_fatal(respan(span, err))
        } else {
            match fn_abi_request {
                FnAbiRequest::OfFnPtr { sig, extra_args } => {
                    span_bug!(
                        span,
                        "Error: {err:?}\n while running `fn_abi_of_fn_ptr. ({sig}, {extra_args:?})`",
                    );
                }
                FnAbiRequest::OfInstance { instance, extra_args } => {
                    span_bug!(
                        span,
                        "Error: {err:?}\n while running `fn_abi_of_instance. ({instance}, {extra_args:?})`",
                    );
                }
            }
        }
    }
}

/// Simplify overflow-checked arithmetic results for use in quantifier bodies.
/// Replaces patterns like `Member(OverflowResultPlus(a, b), "result")` with `Plus(a, b)`.
/// This drops the overflow check, which is acceptable inside quantifier bodies
/// where CBMC requires side-effect-free expressions.
#[allow(clippy::collapsible_if, clippy::cmp_owned)]
fn simplify_overflow_result(expr: &Expr) -> Expr {
    use cbmc::goto_program::BinaryOperator::*;
    match expr.value() {
        // Member(Struct([f0, f1, ...]), "N") → simplify(fN)
        ExprValue::Member { lhs, field } => {
            let simplified_lhs = simplify_overflow_result(lhs);
            match simplified_lhs.value() {
                // If lhs simplified to a Struct, extract the field by index
                ExprValue::Struct { values } => {
                    let field_str = field.to_string();
                    if let Ok(idx) = field_str.parse::<usize>() {
                        if idx < values.len() {
                            return simplify_overflow_result(&values[idx]);
                        }
                    }
                    // "result" field from OverflowResult
                    if field_str == "result" {
                        if let ExprValue::BinOp { op, lhs: a, rhs: b } = simplified_lhs.value() {
                            let simple_op = match op {
                                OverflowResultPlus => Some(Plus),
                                OverflowResultMinus => Some(Minus),
                                OverflowResultMult => Some(Mult),
                                _ => None,
                            };
                            if let Some(op) = simple_op {
                                return simplify_overflow_result(a)
                                    .binop(op, simplify_overflow_result(b));
                            }
                        }
                    }
                    expr.clone()
                }
                // Member(OverflowResultPlus(a,b), "result") → Plus(a,b)
                _ => {
                    if field.to_string() == "result" {
                        if let ExprValue::BinOp { op, lhs: a, rhs: b } = simplified_lhs.value() {
                            let simple_op = match op {
                                OverflowResultPlus => Some(Plus),
                                OverflowResultMinus => Some(Minus),
                                OverflowResultMult => Some(Mult),
                                _ => None,
                            };
                            if let Some(op) = simple_op {
                                return simplify_overflow_result(a)
                                    .binop(op, simplify_overflow_result(b));
                            }
                        }
                    }
                    expr.clone()
                }
            }
        }
        ExprValue::BinOp { op, lhs, rhs } => {
            simplify_overflow_result(lhs).binop(*op, simplify_overflow_result(rhs))
        }
        ExprValue::Typecast(e) => simplify_overflow_result(e).cast_to(expr.typ().clone()),
        ExprValue::If { c, t, e } => simplify_overflow_result(c)
            .ternary(simplify_overflow_result(t), simplify_overflow_result(e)),
        ExprValue::Struct { .. } => {
            // Struct values are not recursed into here because constructing a
            // new Struct expression requires a SymbolTable reference. Instead,
            // overflow simplification happens when individual fields are accessed
            // via the Member handler in inline_as_pure_expr, which extracts and
            // simplifies fields on demand.
            expr.clone()
        }
        _ => expr.clone(),
    }
}
