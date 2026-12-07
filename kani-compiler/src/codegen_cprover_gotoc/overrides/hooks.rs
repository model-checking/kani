// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! This module contains various codegen hooks for functions that require special handling.
//!
//! E.g.: Functions in the Kani library that generate assumptions or symbolic variables.
//!
//! It would be too nasty if we spread around these sort of undocumented hooks in place, so
//! this module addresses this issue.

use crate::codegen_cprover_gotoc::codegen::{PropertyClass, bb_label};
use crate::codegen_cprover_gotoc::{GotocCtx, utils};
use crate::kani_middle::attributes;
use crate::kani_middle::kani_functions::{KaniFunction, KaniHook, try_get_kani_function};
use crate::unwrap_or_return_codegen_unimplemented_stmt;
use cbmc::goto_program::CIntType;
use cbmc::goto_program::Symbol as GotoSymbol;
use cbmc::goto_program::{
    BuiltinFn, Expr, Location, Stmt, StmtBody, SymbolTable, SymbolValues, Type,
};
use cbmc::{InternedString, goto_program::ExprValue};
use rustc_attr_ir::lang_items::LangItem;
use rustc_middle::ty::TyCtxt;
use rustc_public::mir::mono::Instance;
use rustc_public::mir::{BasicBlockIdx, Place};
use rustc_public::rustc_internal;
use rustc_public::ty::ClosureKind;
use rustc_public::ty::FnDef;
use rustc_public::ty::RigidTy;
use rustc_public::ty::TyKind;
use rustc_public::{CrateDef, ty::Span};
use rustc_span::def_id::DefId;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use tracing::debug;

pub trait GotocHook {
    /// if the hook applies, it means the codegen would do something special to it
    fn hook_applies(
        &self,
        _tcx: TyCtxt,
        _instance: Instance,
        _instance_name: &str,
        _kani_tool_attr: Option<&String>,
    ) -> bool;
    /// the handler for codegen
    fn handle(
        &self,
        gcx: &mut GotocCtx,
        instance: Instance,
        fargs: Vec<Expr>,
        assign_to: &Place,
        target: Option<BasicBlockIdx>,
        span: Span,
    ) -> Stmt;

    /// Generate semantics at the start of the hooked function's body.
    ///
    /// Calls whose callee is a function pointer cannot be intercepted at the call site. Hooks
    /// that can be reified as function pointers use this entry statement as a fallback.
    fn codegen_function_entry(
        &self,
        _gcx: &mut GotocCtx,
        _args: Vec<Expr>,
        _span: Span,
    ) -> Option<Stmt> {
        None
    }
}

/// A hook for Kani's `cover` function (declared in `library/kani/src/lib.rs`).
/// The function takes two arguments: a condition expression (bool) and a
/// message (&'static str).
/// The hook codegens the function as a cover property that checks whether the
/// condition is satisfiable. Unlike assertions, cover properties currently do
/// not have an impact on verification success or failure. See
/// <https://github.com/model-checking/kani/blob/main/rfc/src/rfcs/0003-cover-statement.md>
/// for more details.
struct Cover;

const UNEXPECTED_CALL: &str = "Hooks from kani library handled as a map";

/// Extracts a string message from a constant `Expr` produced by one of Kani's
/// hooks (e.g. `kani::cover`, `kani::assert`, `kani::check`, ...).
///
/// The message argument to these functions is typed as `&'static str`, but
/// nothing prevents a user from passing an expression that is not a string
/// literal (e.g. a `const` computed via some indirection). In that case,
/// `extract_const_message` cannot recover the string contents. Rather than
/// panicking (which used to cause an internal compiler error), emit a clean,
/// spanned, user-facing error and abort compilation.
///
/// `construct` should be the user-facing name of the Kani construct being
/// codegen'd (e.g. `"cover"`, `"assert"`), and is only used for the error
/// message.
fn extract_msg_or_err(gcx: &GotocCtx, msg_expr: &Expr, span: Span, construct: &str) -> String {
    gcx.extract_const_message(msg_expr).unwrap_or_else(|| {
        utils::span_err(gcx.tcx, span, format!("`{construct}` message must be a string literal"));
        gcx.tcx.dcx().abort_if_errors();
        // `span_err` above emits a hard error, which `abort_if_errors` is guaranteed to
        // observe and turn into a fatal error, unwinding before we get here.
        unreachable!(
            "rustc should have aborted after the `{construct}` message error emitted above; \
             reaching this point means that error was never counted by the diagnostic context"
        )
    })
}

impl GotocHook for Cover {
    fn hook_applies(
        &self,
        _tcx: TyCtxt,
        _instance: Instance,
        _instance_name: &str,
        _kani_tool_attr: Option<&String>,
    ) -> bool {
        unreachable!("{UNEXPECTED_CALL}")
    }

    fn handle(
        &self,
        gcx: &mut GotocCtx,
        _instance: Instance,
        mut fargs: Vec<Expr>,
        _assign_to: &Place,
        target: Option<BasicBlockIdx>,
        span: Span,
    ) -> Stmt {
        assert_eq!(fargs.len(), 2);
        let cond = fargs.remove(0).cast_to(Type::bool());
        let msg = fargs.remove(0);
        let msg = extract_msg_or_err(gcx, &msg, span, "cover");
        let target = target.unwrap();
        let caller_loc = gcx.codegen_caller_span_stable(span);

        let (msg, reach_stmt) = gcx.codegen_reachability_check(msg, span);

        Stmt::block(
            vec![
                reach_stmt,
                gcx.codegen_cover(cond, &msg, span),
                Stmt::goto(bb_label(target), caller_loc),
            ],
            caller_loc,
        )
    }
}

/// A cover of one of Kani's own vacuity checks (`kani::internal_cover`). Kani generates it like
/// a user cover, but its location has no file, unlike the location of an ordinary user cover:
/// kani-driver recognizes these covers by that (see `is_internal_cover` in kani-driver), so that
/// a user cover with the same text does not pass for one. Path remapping to an empty file can
/// still produce a cover without a file (see `kani::internal_cover`).
struct InternalCover;
impl GotocHook for InternalCover {
    fn hook_applies(
        &self,
        _tcx: TyCtxt,
        _instance: Instance,
        _instance_name: &str,
        _kani_tool_attr: Option<&String>,
    ) -> bool {
        unreachable!("{UNEXPECTED_CALL}")
    }

    fn handle(
        &self,
        gcx: &mut GotocCtx,
        _instance: Instance,
        mut fargs: Vec<Expr>,
        _assign_to: &Place,
        target: Option<BasicBlockIdx>,
        span: Span,
    ) -> Stmt {
        assert_eq!(fargs.len(), 2);
        let cond = fargs.remove(0).cast_to(Type::bool());
        let msg = fargs.remove(0);
        let msg = extract_msg_or_err(gcx, &msg, span, "internal_cover");
        let target = target.unwrap();
        let caller_loc = gcx.codegen_caller_span_stable(span);

        let (msg, reach_stmt) = gcx.codegen_reachability_check(msg, span);
        // The location of the cover keeps its function, which names the property, but has an
        // empty file name, which no source file has.
        let line = match &caller_loc {
            Location::Loc { start_line, .. } => *start_line,
            _ => 0,
        };
        let function = gcx.current_fn().readable_name().to_string();
        let cover_loc = Location::new(String::new(), Some(function), line, None, line, None, &[]);

        Stmt::block(
            vec![
                reach_stmt,
                gcx.codegen_assert(cond.not(), PropertyClass::Cover, &msg, cover_loc),
                Stmt::goto(bb_label(target), caller_loc),
            ],
            caller_loc,
        )
    }
}

struct Assume;
impl GotocHook for Assume {
    fn hook_applies(
        &self,
        _tcx: TyCtxt,
        _instance: Instance,
        _instance_name: &str,
        _kani_tool_attr: Option<&String>,
    ) -> bool {
        unreachable!("{UNEXPECTED_CALL}")
    }

    fn handle(
        &self,
        gcx: &mut GotocCtx,
        instance: Instance,
        mut fargs: Vec<Expr>,
        _assign_to: &Place,
        target: Option<BasicBlockIdx>,
        span: Span,
    ) -> Stmt {
        assert_eq!(fargs.len(), 1);
        let cond = fargs.remove(0).cast_to(Type::bool());
        let target = target.unwrap();
        let loc = gcx.codegen_span_stable(span);
        let mut stmts = vec![];
        // An assumption during a clause evaluation would remove executions of the program, in
        // particular of the caller of a contract replacement. So it must hold. Only the
        // assumptions of the `Arbitrary` implementations and value generators of the Kani library
        // are exempt: they constrain a fresh nondeterministic value with a fixed condition that
        // some value satisfies. The predicate of `kani::any_where` or of a derived `Arbitrary`
        // is user code, which may depend on the state or never hold. The contract's own
        // assumptions use `contract_assume`.
        if !fresh_value_assumption(gcx, gcx.current_fn().instance_stable(), instance)
            && let Some(depth) = gcx.clause_depth_in_clause_code()
        {
            let zero = Expr::int_constant(0, depth.typ().clone());
            stmts.push(gcx.codegen_assert(
                depth.eq(zero).or(cond.clone()),
                PropertyClass::ContractClause,
                "contract clause assumes a condition that does not always hold",
                loc,
            ));
        }
        stmts.push(gcx.codegen_assume(cond, loc));
        stmts.push(Stmt::goto(bb_label(target), loc));
        Stmt::block(stmts, loc)
    }

    fn codegen_function_entry(
        &self,
        gcx: &mut GotocCtx,
        mut args: Vec<Expr>,
        span: Span,
    ) -> Option<Stmt> {
        assert_eq!(args.len(), 1);
        let cond = args.remove(0).cast_to(Type::bool());
        let mut stmts = vec![];
        // A call through a function pointer, e.g. `kani::assume` passed as `fn(bool)`, which a
        // clause evaluation may make: check the assumption there as `handle` does. The library's
        // own assumptions call the hook directly, so they are not affected.
        if let Some(depth) = clause_depth(gcx) {
            let zero = Expr::int_constant(0, depth.typ().clone());
            stmts.push(gcx.codegen_assert(
                depth.eq(zero).or(cond.clone()),
                PropertyClass::ContractClause,
                "contract clause assumes a condition that does not always hold",
                gcx.codegen_caller_span_stable(span),
            ));
        }
        let loc = gcx.codegen_span_stable(span);
        stmts.push(gcx.codegen_assume(cond, loc));
        Some(Stmt::block(stmts, loc))
    }
}

/// Whether `function`, which calls the `kani::assume` hook `assume`, only constrains a fresh
/// nondeterministic value with a fixed condition of the Kani library: it is a method of an
/// `Arbitrary` or `BoundedArbitrary` implementation of the Kani library, or one of its value
/// generators, or it is `kani::any_where` called with a predicate that one of those defines. User
/// code cannot add functions to the Kani library, and `any_where` with a predicate of user code
/// stays checked.
fn fresh_value_assumption(gcx: &GotocCtx, function: Instance, assume: Instance) -> bool {
    if function.def.krate() != assume.def.krate() {
        return false;
    }
    let tcx = gcx.tcx;
    let kani = rustc_internal::internal(tcx, assume.def.def_id()).krate;
    let fresh_value_generator = |def_id: DefId| {
        def_id.krate == kani
            && (matches!(
                tcx.item_name(def_id).as_str(),
                "any_range"
                    | "any_slice_ref"
                    | "any_char_slice_searcher"
                    | "any_slice_ref_unbounded"
                    | "any_slice_mut_unbounded"
                    | "any_vec_unbounded"
                    | "any_vec"
                    | "any_alloc_status"
                    | "create_in_bounds_ptr"
            ) || tcx.trait_impl_of_assoc(def_id).is_some_and(|impl_id| {
                let trait_id = tcx.impl_trait_ref(impl_id).skip_binder().def_id;
                trait_id.krate == kani
                    && matches!(tcx.item_name(trait_id).as_str(), "Arbitrary" | "BoundedArbitrary")
            }))
    };
    let def_id = rustc_internal::internal(tcx, function.def.def_id());
    if fresh_value_generator(def_id) {
        return true;
    }
    // `kani::any_where::<T, F>`: the predicate `F` is a closure, which its defining function owns.
    tcx.item_name(def_id).as_str() == "any_where"
        && function.args().0.iter().any(|arg| {
            matches!(arg.ty().map(|ty| ty.kind()), Some(TyKind::RigidTy(RigidTy::Closure(closure, _)))
                if fresh_value_generator(tcx.typeck_root_def_id(rustc_internal::internal(tcx, closure.def_id()))))
        })
}

/// The depth of contract clause evaluation (`CONTRACT_CLAUSE_DEPTH` in `kani_core`), if the
/// harness evaluates clauses.
fn clause_depth(gcx: &GotocCtx) -> Option<Expr> {
    gcx.symbol_table.lookup(CLAUSE_DEPTH_SYMBOL).map(|s| s.to_expr())
}

/// The symbol of `CONTRACT_CLAUSE_DEPTH` in `kani_core`.
pub(crate) const CLAUSE_DEPTH_SYMBOL: &str = "__CPROVER_kani_contract_clause_depth";

/// A global of the state of the clause effect check (see `clause_effects_enter` in `kani_core`).
/// The `__CPROVER_` prefix keeps `--nondet-static` from havocking it. Only the hooks of
/// `__VERIFIER` functions write it, which DFCC does not instrument.
fn clause_global(gcx: &mut GotocCtx, name: &str, typ: Type, init: Expr, loc: Location) -> Expr {
    gcx.ensure_global_var_init(name, false, false, typ, loc, move |_, _| init.clone()).to_expr()
}

/// The depth of the clause evaluation that the check tracks, or 0 if it tracks none.
fn clause_tracked_depth(gcx: &mut GotocCtx, typ: Type, loc: Location) -> Expr {
    let zero = Expr::int_constant(0, typ.clone());
    clause_global(gcx, "__CPROVER_kani_clause_tracked_depth", typ, zero, loc)
}

/// The object that the tracked clause evaluation tracks, chosen on entry.
fn clause_target(gcx: &mut GotocCtx, loc: Location) -> Expr {
    let zero = Expr::int_constant(0, Type::size_t());
    clause_global(gcx, "__CPROVER_kani_clause_target", Type::size_t(), zero, loc)
}

/// Whether the tracked clause evaluation created the tracked object.
fn clause_target_owned(gcx: &mut GotocCtx, loc: Location) -> Expr {
    clause_global(gcx, "__CPROVER_kani_clause_target_owned", Type::bool(), Expr::bool_false(), loc)
}

/// Whether the tracked clause evaluation saved a byte of the tracked object.
fn clause_tracking(gcx: &mut GotocCtx, loc: Location) -> Expr {
    clause_global(gcx, "__CPROVER_kani_clause_tracking", Type::bool(), Expr::bool_false(), loc)
}

/// The address of the saved byte.
fn clause_tracked(gcx: &mut GotocCtx, loc: Location) -> Expr {
    let typ = Type::unsigned_int(8).to_pointer();
    let null = typ.null();
    clause_global(gcx, "__CPROVER_kani_clause_tracked", typ, null, loc)
}

/// The value of the saved byte at the first write to the tracked object.
fn clause_tracked_value(gcx: &mut GotocCtx, loc: Location) -> Expr {
    let typ = Type::unsigned_int(8);
    let zero = Expr::int_constant(0, typ.clone());
    clause_global(gcx, "__CPROVER_kani_clause_tracked_value", typ, zero, loc)
}

/// The hooks of the clause effect check (see `clause_effects_enter` in `kani_core`, and
/// `ClauseEffectPass`, which inserts the calls).
///
/// The check tracks one clause evaluation at a time (`tracked_depth`, its depth of evaluation).
/// When an evaluation starts and none is tracked, the check chooses nondeterministically whether
/// to track it, at any depth, so that an evaluation nested in another one is checked too. The
/// tracked evaluation chooses one object (`target`). The first write to it, if the evaluation did
/// not create it, saves one of its bytes, also chosen nondeterministically. The end of the
/// evaluation checks that the byte has its saved value. A failure on one choice is a failure of
/// the check, so over all choices this checks every byte of every object that existed when each
/// evaluation started, without per-object state. The code of the evaluations nested in the
/// tracked one is part of it: the objects that they create are its own. A write that is undone
/// before the end, such as the borrow flag of a `RefCell`, is not an effect.
///
/// The choices are demonic: the check only asserts, it never assumes anything about the program.
#[derive(Clone, Copy)]
enum ClauseHook {
    Enter,
    Exit,
    Check,
    MarkOwned,
    Write,
    Dealloc,
    Forbid,
}

impl GotocHook for ClauseHook {
    fn hook_applies(
        &self,
        _tcx: TyCtxt,
        _instance: Instance,
        _instance_name: &str,
        _kani_tool_attr: Option<&String>,
    ) -> bool {
        unreachable!("{UNEXPECTED_CALL}")
    }

    fn handle(
        &self,
        gcx: &mut GotocCtx,
        _instance: Instance,
        mut fargs: Vec<Expr>,
        assign_to: &Place,
        target: Option<BasicBlockIdx>,
        span: Span,
    ) -> Stmt {
        let loc = gcx.codegen_span_stable(span);
        let target = target.unwrap();
        // `clause_effects_check(value)` returns its argument (codegen omits an argument of a
        // zero-sized type, which needs no assignment).
        let result = if let ClauseHook::Check = self
            && !fargs.is_empty()
        {
            let value = fargs.remove(0);
            let place = unwrap_or_return_codegen_unimplemented_stmt!(
                gcx,
                gcx.codegen_place_stable(assign_to, loc)
            );
            Some(place.goto_expr.assign(value, loc))
        } else {
            None
        };
        let Some(depth) = clause_depth(gcx) else {
            // The harness never evaluates a clause.
            return Stmt::block(
                result.into_iter().chain([Stmt::goto(bb_label(target), loc)]).collect(),
                loc,
            );
        };
        let zero = Expr::int_constant(0, depth.typ().clone());
        // Whether an evaluation is tracked. The evaluation that runs is the tracked one, or one
        // nested in it.
        let tracked_depth = clause_tracked_depth(gcx, depth.typ().clone(), loc);
        let in_tracked = tracked_depth.clone().neq(zero.clone());
        let body = match self {
            // `enter_contract_clause` calls it once it raised the depth: `depth` is the depth of
            // the evaluation that starts.
            ClauseHook::Enter => {
                let obj = clause_target(gcx, loc);
                let owned = clause_target_owned(gcx, loc);
                let tracking = clause_tracking(gcx, loc);
                let choose = in_tracked.not().and(Expr::nondet(Type::bool()));
                choose.if_then_else(
                    Stmt::block(
                        vec![
                            tracked_depth.assign(depth.clone(), loc),
                            obj.assign(Expr::nondet(Type::size_t()), loc),
                            owned.assign(Expr::bool_false(), loc),
                            tracking.assign(Expr::bool_false(), loc),
                        ],
                        loc,
                    ),
                    None,
                    loc,
                )
            }
            // `exit_contract_clause` calls it before it lowers the depth: `depth` is the depth of
            // the evaluation that ends.
            ClauseHook::Exit => {
                let tracking = clause_tracking(gcx, loc);
                tracked_depth.clone().eq(depth.clone()).if_then_else(
                    Stmt::block(
                        vec![
                            tracked_depth.assign(zero.clone(), loc),
                            tracking.assign(Expr::bool_false(), loc),
                        ],
                        loc,
                    ),
                    None,
                    loc,
                )
            }
            ClauseHook::Check => {
                // The tracked pointer is valid whenever the check reads it: it points into an
                // object that existed when the tracked evaluation started, and that is still
                // alive at its end. A deallocation of it fails `Dealloc`, and the evaluation
                // starts and ends in the same function, so the frames that existed when it
                // started still exist. So CBMC's pointer checks would only add properties.
                let loc = gcx.codegen_span_stable_with_pragmas(span, &["disable:pointer-check"]);
                let tracking = clause_tracking(gcx, loc);
                let tracked = clause_tracked(gcx, loc);
                let value = clause_tracked_value(gcx, loc);
                // Only the end of the tracked evaluation, not of one nested in it.
                let ends_tracked = tracked_depth.eq(depth.clone());
                gcx.codegen_assert(
                    ends_tracked.and(tracking).not().or(tracked.dereference().eq(value)),
                    PropertyClass::ContractClause,
                    "contract clause changes memory that it did not allocate",
                    loc,
                )
            }
            ClauseHook::MarkOwned => {
                let ptr = fargs.remove(0).cast_to(Type::void_pointer());
                let obj = clause_target(gcx, loc);
                let owned = clause_target_owned(gcx, loc);
                in_tracked.and(ptr.pointer_object().eq(obj)).if_then_else(
                    owned.assign(Expr::bool_true(), loc),
                    None,
                    loc,
                )
            }
            ClauseHook::Dealloc => {
                let ptr = fargs.remove(0).cast_to(Type::void_pointer());
                let obj = clause_target(gcx, loc);
                let owned = clause_target_owned(gcx, loc);
                let loc = gcx.codegen_caller_span_stable(span);
                let ok = in_tracked
                    .not()
                    .or(ptr.clone().is_nonnull().not())
                    .or(ptr.pointer_object().neq(obj))
                    .or(owned);
                gcx.codegen_assert(
                    ok,
                    PropertyClass::ContractClause,
                    "contract clause deallocates memory that it did not allocate",
                    loc,
                )
            }
            ClauseHook::Forbid => {
                let msg = fargs.remove(0);
                let msg = extract_msg_or_err(gcx, &msg, span, "clause_forbid");
                let loc = gcx.codegen_caller_span_stable(span);
                gcx.codegen_assert(depth.eq(zero), PropertyClass::ContractClause, &msg, loc)
            }
            ClauseHook::Write => {
                let ptr = fargs.remove(0).cast_to(Type::unsigned_int(8).to_pointer());
                let void_ptr = ptr.clone().cast_to(Type::void_pointer());
                let obj = clause_target(gcx, loc);
                let owned = clause_target_owned(gcx, loc);
                let tracking = clause_tracking(gcx, loc);
                let tracked = clause_tracked(gcx, loc);
                let value = clause_tracked_value(gcx, loc);
                let first_write = in_tracked
                    .and(void_ptr.clone().pointer_object().eq(obj))
                    .and(owned.not())
                    .and(tracking.clone().not());
                let (offset, offset_decl) =
                    gcx.decl_temp_variable(Type::size_t(), Some(Expr::nondet(Type::size_t())), loc);
                let ssize = Type::ssize_t();
                let delta = offset
                    .clone()
                    .cast_to(ssize.clone())
                    .sub(void_ptr.clone().pointer_offset().cast_to(ssize));
                // The offset is a fresh value: the assumption constrains nothing else.
                first_write.if_then_else(
                    Stmt::block(
                        vec![
                            offset_decl,
                            Stmt::assume(offset.lt(void_ptr.object_size()), loc),
                            tracking.assign(Expr::bool_true(), loc),
                            tracked.clone().assign(ptr.plus(delta), loc),
                            value.assign(tracked.dereference(), loc),
                        ],
                        loc,
                    ),
                    None,
                    loc,
                )
            }
        };
        Stmt::block(
            [body].into_iter().chain(result).chain([Stmt::goto(bb_label(target), loc)]).collect(),
            loc,
        )
    }
}

/// `kani::internal::contract_assume(cond)`: an assumption of the contract itself (see
/// `contract_assume` in `kani_core`). Unlike `kani::assume`, it is not checked in clause code.
struct ContractAssume;
impl GotocHook for ContractAssume {
    fn hook_applies(
        &self,
        _tcx: TyCtxt,
        _instance: Instance,
        _instance_name: &str,
        _kani_tool_attr: Option<&String>,
    ) -> bool {
        unreachable!("{UNEXPECTED_CALL}")
    }

    fn handle(
        &self,
        gcx: &mut GotocCtx,
        _instance: Instance,
        mut fargs: Vec<Expr>,
        _assign_to: &Place,
        target: Option<BasicBlockIdx>,
        span: Span,
    ) -> Stmt {
        assert_eq!(fargs.len(), 1);
        let cond = fargs.remove(0).cast_to(Type::bool());
        let loc = gcx.codegen_span_stable(span);
        Stmt::block(
            vec![gcx.codegen_assume(cond, loc), Stmt::goto(bb_label(target.unwrap()), loc)],
            loc,
        )
    }
}

/// `kani::assert(cond, msg)`: a Kani check of class [`PropertyClass::Assertion`].
struct Assert;
impl GotocHook for Assert {
    fn hook_applies(
        &self,
        _tcx: TyCtxt,
        _instance: Instance,
        _instance_name: &str,
        _kani_tool_attr: Option<&String>,
    ) -> bool {
        unreachable!("{UNEXPECTED_CALL}")
    }

    fn handle(
        &self,
        gcx: &mut GotocCtx,
        _instance: Instance,
        fargs: Vec<Expr>,
        _assign_to: &Place,
        target: Option<BasicBlockIdx>,
        span: Span,
    ) -> Stmt {
        codegen_assert_hook(gcx, fargs, target, span, PropertyClass::Assertion)
    }

    fn codegen_function_entry(
        &self,
        gcx: &mut GotocCtx,
        mut args: Vec<Expr>,
        span: Span,
    ) -> Option<Stmt> {
        assert_eq!(args.len(), 2);
        let cond = args.remove(0).cast_to(Type::bool());
        Some(gcx.codegen_assert_assume(
            cond,
            PropertyClass::Assertion,
            "kani::assert called through a function pointer",
            gcx.codegen_caller_span_stable(span),
        ))
    }
}

/// `kani::panic_assert(cond, msg)`, which Kani's `assert!`, `assert_eq!` and `assert_ne!`
/// overrides call: a Rust assertion, so a failure is a panic ([`PropertyClass::Panic`]).
struct PanicAssert;
impl GotocHook for PanicAssert {
    fn hook_applies(
        &self,
        _tcx: TyCtxt,
        _instance: Instance,
        _instance_name: &str,
        _kani_tool_attr: Option<&String>,
    ) -> bool {
        unreachable!("{UNEXPECTED_CALL}")
    }

    fn handle(
        &self,
        gcx: &mut GotocCtx,
        _instance: Instance,
        fargs: Vec<Expr>,
        _assign_to: &Place,
        target: Option<BasicBlockIdx>,
        span: Span,
    ) -> Stmt {
        codegen_assert_hook(gcx, fargs, target, span, PropertyClass::Panic)
    }
}

/// Generate `assert(cond); assume(cond)` with a reachability check for a call to an
/// assertion hook taking `(cond: bool, msg: &'static str)`.
fn codegen_assert_hook(
    gcx: &mut GotocCtx,
    mut fargs: Vec<Expr>,
    target: Option<BasicBlockIdx>,
    span: Span,
    property_class: PropertyClass,
) -> Stmt {
    assert_eq!(fargs.len(), 2);
    let cond = fargs.remove(0).cast_to(Type::bool());
    let msg = fargs.remove(0);
    let msg = extract_msg_or_err(gcx, &msg, span, "assert");
    let target = target.unwrap();
    let caller_loc = gcx.codegen_caller_span_stable(span);

    let (msg, reach_stmt) = gcx.codegen_reachability_check(msg, span);

    Stmt::block(
        vec![
            reach_stmt,
            gcx.codegen_assert_assume(cond, property_class, &msg, caller_loc),
            Stmt::goto(bb_label(target), caller_loc),
        ],
        caller_loc,
    )
}

struct UnsupportedCheck;
impl GotocHook for UnsupportedCheck {
    fn hook_applies(
        &self,
        _tcx: TyCtxt,
        _instance: Instance,
        _instance_name: &str,
        _kani_tool_attr: Option<&String>,
    ) -> bool {
        unreachable!("{UNEXPECTED_CALL}")
    }

    fn handle(
        &self,
        gcx: &mut GotocCtx,
        _instance: Instance,
        mut fargs: Vec<Expr>,
        _assign_to: &Place,
        target: Option<BasicBlockIdx>,
        span: Span,
    ) -> Stmt {
        assert_eq!(fargs.len(), 1);
        let msg = fargs.pop().unwrap();
        let msg = extract_msg_or_err(gcx, &msg, span, "unsupported");
        let caller_loc = gcx.codegen_caller_span_stable(span);
        if let Some(target) = target {
            Stmt::block(
                vec![
                    gcx.codegen_assert_assume_false(
                        PropertyClass::UnsupportedConstruct,
                        &msg,
                        caller_loc,
                    ),
                    Stmt::goto(bb_label(target), caller_loc),
                ],
                caller_loc,
            )
        } else {
            gcx.codegen_assert_assume_false(PropertyClass::UnsupportedConstruct, &msg, caller_loc)
        }
    }
}

struct SafetyCheck;
impl GotocHook for SafetyCheck {
    fn hook_applies(
        &self,
        _tcx: TyCtxt,
        _instance: Instance,
        _instance_name: &str,
        _kani_tool_attr: Option<&String>,
    ) -> bool {
        unreachable!("{UNEXPECTED_CALL}")
    }

    fn handle(
        &self,
        gcx: &mut GotocCtx,
        _instance: Instance,
        mut fargs: Vec<Expr>,
        _assign_to: &Place,
        target: Option<BasicBlockIdx>,
        span: Span,
    ) -> Stmt {
        assert_eq!(fargs.len(), 2);
        let msg = fargs.pop().unwrap();
        let cond = fargs.pop().unwrap().cast_to(Type::bool());
        let msg = extract_msg_or_err(gcx, &msg, span, "safety_check");
        let target = target.unwrap();
        let caller_loc = gcx.codegen_caller_span_stable(span);
        Stmt::block(
            vec![
                gcx.codegen_assert_assume(cond, PropertyClass::SafetyCheck, &msg, caller_loc),
                Stmt::goto(bb_label(target), caller_loc),
            ],
            caller_loc,
        )
    }
}

struct SafetyCheckNoAssume;
impl GotocHook for SafetyCheckNoAssume {
    fn hook_applies(
        &self,
        _tcx: TyCtxt,
        _instance: Instance,
        _instance_name: &str,
        _kani_tool_attr: Option<&String>,
    ) -> bool {
        unreachable!("{UNEXPECTED_CALL}")
    }

    fn handle(
        &self,
        gcx: &mut GotocCtx,
        _instance: Instance,
        mut fargs: Vec<Expr>,
        _assign_to: &Place,
        target: Option<BasicBlockIdx>,
        span: Span,
    ) -> Stmt {
        assert_eq!(fargs.len(), 2);
        let msg = fargs.pop().unwrap();
        let cond = fargs.pop().unwrap().cast_to(Type::bool());
        let msg = extract_msg_or_err(gcx, &msg, span, "safety_check_no_assume");
        let target = target.unwrap();
        let caller_loc = gcx.codegen_caller_span_stable(span);
        Stmt::block(
            vec![
                gcx.codegen_assert(cond, PropertyClass::SafetyCheck, &msg, caller_loc),
                Stmt::goto(bb_label(target), caller_loc),
            ],
            caller_loc,
        )
    }
}

// TODO: Remove this and replace occurrences with `SanityCheck`.
struct Check;
impl GotocHook for Check {
    fn hook_applies(
        &self,
        _tcx: TyCtxt,
        _instance: Instance,
        _instance_name: &str,
        _kani_tool_attr: Option<&String>,
    ) -> bool {
        unreachable!("{UNEXPECTED_CALL}")
    }

    fn handle(
        &self,
        gcx: &mut GotocCtx,
        _instance: Instance,
        mut fargs: Vec<Expr>,
        _assign_to: &Place,
        target: Option<BasicBlockIdx>,
        span: Span,
    ) -> Stmt {
        assert_eq!(fargs.len(), 2);
        let cond = fargs.remove(0).cast_to(Type::bool());
        let msg = fargs.remove(0);
        let msg = extract_msg_or_err(gcx, &msg, span, "check");
        let target = target.unwrap();
        let caller_loc = gcx.codegen_caller_span_stable(span);

        let (msg, reach_stmt) = gcx.codegen_reachability_check(msg, span);

        Stmt::block(
            vec![
                reach_stmt,
                gcx.codegen_assert(cond, PropertyClass::Assertion, &msg, caller_loc),
                Stmt::goto(bb_label(target), caller_loc),
            ],
            caller_loc,
        )
    }
}

struct Nondet;

impl GotocHook for Nondet {
    fn hook_applies(
        &self,
        _tcx: TyCtxt,
        _instance: Instance,
        _instance_name: &str,
        _kani_tool_attr: Option<&String>,
    ) -> bool {
        unreachable!("{UNEXPECTED_CALL}")
    }

    fn handle(
        &self,
        gcx: &mut GotocCtx,
        _instance: Instance,
        fargs: Vec<Expr>,
        assign_to: &Place,
        target: Option<BasicBlockIdx>,
        span: Span,
    ) -> Stmt {
        assert!(fargs.is_empty());
        let loc = gcx.codegen_span_stable(span);
        let target = target.unwrap();
        let pt = gcx.place_ty_stable(assign_to);
        if pt.kind().is_unit() {
            Stmt::goto(bb_label(target), loc)
        } else {
            let pe = unwrap_or_return_codegen_unimplemented_stmt!(
                gcx,
                gcx.codegen_place_stable(assign_to, loc)
            )
            .goto_expr;
            Stmt::block(
                vec![
                    pe.assign(gcx.codegen_ty_stable(pt).nondet(), loc),
                    Stmt::goto(bb_label(target), loc),
                ],
                loc,
            )
        }
    }
}

/// Handles panic calls, including rewritten native assertions targeting `panic_stub`.
/// For those calls, operand 0 supplies the diagnostic and the remaining operands are
/// evaluated in order to preserve their safety checks.
struct Panic;

impl GotocHook for Panic {
    fn hook_applies(
        &self,
        tcx: TyCtxt,
        instance: Instance,
        instance_name: &str,
        kani_tool_attr: Option<&String>,
    ) -> bool {
        let def_id = rustc_internal::internal(tcx, instance.def.def_id());

        // we check the attributes to make sure this hook applies to
        // panic functions we've stubbed too
        kani_tool_attr.is_some_and(|kani| kani.contains("PanicStub"))
            || Some(def_id) == tcx.lang_items().panic_fn()
            || tcx.is_lang_item(def_id, LangItem::PanicDisplay)
            || Some(def_id) == tcx.lang_items().panic_fmt()
            || Some(def_id) == tcx.lang_items().begin_panic_fn()
            // The diverging error path of string slicing. It is not a lang
            // item, and (since nightly-2026-02-16) its message formatting
            // uses `floor_char_boundary`/`ceil_char_boundary`, whose loops
            // get codegen'd into every slicing call site and blow up
            // symbolic execution. Treating it as a panic (which Kani models
            // as `assert false` anyway) skips that dead formatting code.
            || instance_name == "core::str::slice_error_fail"
    }

    fn handle(
        &self,
        gcx: &mut GotocCtx,
        _instance: Instance,
        fargs: Vec<Expr>,
        _assign_to: &Place,
        _target: Option<BasicBlockIdx>,
        span: Span,
    ) -> Stmt {
        gcx.codegen_panic(span, fargs)
    }
}

/// Encodes __CPROVER_r_ok(ptr, size)
struct IsAllocated;
impl GotocHook for IsAllocated {
    fn hook_applies(
        &self,
        _tcx: TyCtxt,
        _instance: Instance,
        _instance_name: &str,
        _kani_tool_attr: Option<&String>,
    ) -> bool {
        unreachable!("{UNEXPECTED_CALL}")
    }

    fn handle(
        &self,
        gcx: &mut GotocCtx,
        _instance: Instance,
        mut fargs: Vec<Expr>,
        assign_to: &Place,
        target: Option<BasicBlockIdx>,
        span: Span,
    ) -> Stmt {
        assert_eq!(fargs.len(), 2);
        let size = fargs.pop().unwrap();
        let ptr = fargs.pop().unwrap().cast_to(Type::void_pointer());
        let target = target.unwrap();
        let loc = gcx.codegen_caller_span_stable(span);
        let ret_place = unwrap_or_return_codegen_unimplemented_stmt!(
            gcx,
            gcx.codegen_place_stable(assign_to, loc)
        );
        let ret_type = ret_place.goto_expr.typ().clone();

        Stmt::block(
            vec![
                ret_place.goto_expr.assign(Expr::read_ok(ptr, size).cast_to(ret_type), loc),
                Stmt::goto(bb_label(target), loc),
            ],
            loc,
        )
    }
}

/// Whether the caller is the instance of the function under contract verification whose
/// `modifies` clause the contract instrumentation enforces (see
/// `GotocCtx::enforced_contract_instance`). The contract pass inserts the call in the body of
/// every instance of that function, before Kani picks the enforced instance, so the result is
/// only known here.
struct IsEnforcedContractInstance;
impl GotocHook for IsEnforcedContractInstance {
    fn hook_applies(
        &self,
        _tcx: TyCtxt,
        _instance: Instance,
        _instance_name: &str,
        _kani_tool_attr: Option<&String>,
    ) -> bool {
        unreachable!("{UNEXPECTED_CALL}")
    }

    fn handle(
        &self,
        gcx: &mut GotocCtx,
        _instance: Instance,
        fargs: Vec<Expr>,
        assign_to: &Place,
        target: Option<BasicBlockIdx>,
        span: Span,
    ) -> Stmt {
        assert!(fargs.is_empty());
        let enforced = gcx.enforced_contract_instance == Some(gcx.current_fn().instance_stable());
        let target = target.unwrap();
        let loc = gcx.codegen_caller_span_stable(span);
        let ret_place = unwrap_or_return_codegen_unimplemented_stmt!(
            gcx,
            gcx.codegen_place_stable(assign_to, loc)
        );
        let ret_type = ret_place.goto_expr.typ().clone();
        Stmt::block(
            vec![
                ret_place.goto_expr.assign(Expr::bool_constant(enforced).cast_to(ret_type), loc),
                Stmt::goto(bb_label(target), loc),
            ],
            loc,
        )
    }
}

/// This is the hook for the `kani::float::float_to_int_in_range` intrinsic
/// TODO: This should be replaced by a Rust function instead so that it's
/// independent of the backend
struct FloatToIntInRange;
impl GotocHook for FloatToIntInRange {
    fn hook_applies(
        &self,
        _tcx: TyCtxt,
        _instance: Instance,
        _instance_name: &str,
        _kani_tool_attr: Option<&String>,
    ) -> bool {
        unreachable!("{UNEXPECTED_CALL}")
    }

    fn handle(
        &self,
        gcx: &mut GotocCtx,
        instance: Instance,
        mut fargs: Vec<Expr>,
        assign_to: &Place,
        target: Option<BasicBlockIdx>,
        span: Span,
    ) -> Stmt {
        assert_eq!(fargs.len(), 1);
        let float = fargs.remove(0);
        let target = target.unwrap();
        let loc = gcx.codegen_span_stable(span);

        let generic_args = instance.args().0;
        let RigidTy::Float(float_ty) = *generic_args[0].expect_ty().kind().rigid().unwrap() else {
            unreachable!()
        };
        let integral_ty = generic_args[1].expect_ty().kind().rigid().unwrap().clone();

        let is_in_range = utils::codegen_in_range_expr(
            &float,
            float_ty,
            integral_ty,
            gcx.symbol_table.machine_model(),
        )
        .cast_to(Type::CInteger(CIntType::Bool));

        let pe = unwrap_or_return_codegen_unimplemented_stmt!(
            gcx,
            gcx.codegen_place_stable(assign_to, loc)
        )
        .goto_expr;

        Stmt::block(vec![pe.assign(is_in_range, loc), Stmt::goto(bb_label(target), loc)], loc)
    }
}

/// Encodes __CPROVER_pointer_object(ptr)
struct PointerObject;
impl GotocHook for PointerObject {
    fn hook_applies(
        &self,
        _tcx: TyCtxt,
        _instance: Instance,
        _instance_name: &str,
        _kani_tool_attr: Option<&String>,
    ) -> bool {
        unreachable!("{UNEXPECTED_CALL}")
    }

    fn handle(
        &self,
        gcx: &mut GotocCtx,
        _instance: Instance,
        mut fargs: Vec<Expr>,
        assign_to: &Place,
        target: Option<BasicBlockIdx>,
        span: Span,
    ) -> Stmt {
        assert_eq!(fargs.len(), 1);
        let ptr = fargs.pop().unwrap().cast_to(Type::void_pointer());
        let target = target.unwrap();
        let loc = gcx.codegen_caller_span_stable(span);
        let ret_place = unwrap_or_return_codegen_unimplemented_stmt!(
            gcx,
            gcx.codegen_place_stable(assign_to, loc)
        );
        let ret_type = ret_place.goto_expr.typ().clone();

        Stmt::block(
            vec![
                ret_place.goto_expr.assign(Expr::pointer_object(ptr).cast_to(ret_type), loc),
                Stmt::goto(bb_label(target), loc),
            ],
            loc,
        )
    }
}

/// Encodes __CPROVER_pointer_offset(ptr)
struct PointerOffset;
impl GotocHook for PointerOffset {
    fn hook_applies(
        &self,
        _tcx: TyCtxt,
        _instance: Instance,
        _instance_name: &str,
        _kani_tool_attr: Option<&String>,
    ) -> bool {
        unreachable!("{UNEXPECTED_CALL}")
    }

    fn handle(
        &self,
        gcx: &mut GotocCtx,
        _instance: Instance,
        mut fargs: Vec<Expr>,
        assign_to: &Place,
        target: Option<BasicBlockIdx>,
        span: Span,
    ) -> Stmt {
        assert_eq!(fargs.len(), 1);
        let ptr = fargs.pop().unwrap().cast_to(Type::void_pointer());
        let target = target.unwrap();
        let loc = gcx.codegen_caller_span_stable(span);
        let ret_place = unwrap_or_return_codegen_unimplemented_stmt!(
            gcx,
            gcx.codegen_place_stable(assign_to, loc)
        );
        let ret_type = ret_place.goto_expr.typ().clone();

        Stmt::block(
            vec![
                ret_place.goto_expr.assign(Expr::pointer_offset(ptr).cast_to(ret_type), loc),
                Stmt::goto(bb_label(target), loc),
            ],
            loc,
        )
    }
}

struct RustAlloc;
// Removing this hook causes regression failures.
// https://github.com/model-checking/kani/issues/1170
impl GotocHook for RustAlloc {
    fn hook_applies(
        &self,
        _tcx: TyCtxt,
        _instance: Instance,
        instance_name: &str,
        _kani_tool_attr: Option<&String>,
    ) -> bool {
        instance_name == "alloc::alloc::exchange_malloc"
    }

    fn handle(
        &self,
        gcx: &mut GotocCtx,
        instance: Instance,
        mut fargs: Vec<Expr>,
        assign_to: &Place,
        target: Option<BasicBlockIdx>,
        span: Span,
    ) -> Stmt {
        debug!(?instance, "Replace allocation");
        let loc = gcx.codegen_span_stable(span);
        let target = target.unwrap();
        let size = fargs.remove(0);
        Stmt::block(
            vec![
                unwrap_or_return_codegen_unimplemented_stmt!(
                    gcx,
                    gcx.codegen_place_stable(assign_to, loc)
                )
                .goto_expr
                .assign(
                    BuiltinFn::Malloc
                        .call(vec![size], loc)
                        .cast_to(Type::unsigned_int(8).to_pointer()),
                    loc,
                ),
                Stmt::goto(bb_label(target), loc),
            ],
            loc,
        )
    }
}

/// This hook intercepts calls to `memcmp` and skips CBMC's pointer checks if the number of bytes to be compared is zero.
/// See issue <https://github.com/model-checking/kani/issues/1489>
///
/// This compiles `memcmp(first, second, count)` to:
/// ```c
/// count_var = count;
/// first_var = first;
/// second_var = second;
/// count_var == 0 && first_var != NULL && second_var != NULL ? 0 : memcmp(first_var, second_var, count_var)
/// ```
pub struct MemCmp;

impl GotocHook for MemCmp {
    fn hook_applies(
        &self,
        _tcx: TyCtxt,
        _instance: Instance,
        instance_name: &str,
        _kani_tool_attr: Option<&String>,
    ) -> bool {
        instance_name == "core::slice::cmp::memcmp" || instance_name == "std::slice::cmp::memcmp"
    }

    fn handle(
        &self,
        gcx: &mut GotocCtx,
        instance: Instance,
        mut fargs: Vec<Expr>,
        assign_to: &Place,
        target: Option<BasicBlockIdx>,
        span: Span,
    ) -> Stmt {
        let loc = gcx.codegen_span_stable(span);
        let target = target.unwrap();
        let first = fargs.remove(0);
        let second = fargs.remove(0);
        let count = fargs.remove(0);
        let (count_var, count_decl) = gcx.decl_temp_variable(count.typ().clone(), Some(count), loc);
        let (first_var, first_decl) = gcx.decl_temp_variable(first.typ().clone(), Some(first), loc);
        let (second_var, second_decl) =
            gcx.decl_temp_variable(second.typ().clone(), Some(second), loc);
        let is_count_zero = count_var.clone().is_zero();
        // We have to ensure that the pointers are valid even if we're comparing zero bytes.
        // According to Rust's current definition (see https://github.com/model-checking/kani/issues/1489),
        // this means they have to be non-null and aligned.
        // But alignment is automatically satisfied because `memcmp` takes `*const u8` pointers.
        let is_first_ok = first_var.clone().is_nonnull();
        let is_second_ok = second_var.clone().is_nonnull();
        let should_skip_pointer_checks = is_count_zero.and(is_first_ok).and(is_second_ok);
        let place_expr = unwrap_or_return_codegen_unimplemented_stmt!(
            gcx,
            gcx.codegen_place_stable(assign_to, loc)
        )
        .goto_expr;
        let rhs = should_skip_pointer_checks.ternary(
            Expr::int_constant(0, place_expr.typ().clone()), // zero bytes are always equal (as long as pointers are nonnull and aligned)
            gcx.codegen_func_expr(instance, loc).call(vec![first_var, second_var, count_var]),
        );
        let code = place_expr.assign(rhs, loc).with_location(loc);
        Stmt::block(
            vec![count_decl, first_decl, second_decl, code, Stmt::goto(bb_label(target), loc)],
            loc,
        )
    }
}

/// A builtin that is essentially a C-style dereference operation, creating an
/// unsafe shallow copy. Importantly either this copy or the original needs to
/// be `mem::forget`en or a double-free will occur.
///
/// Takes in a `&T` reference and returns a `T` (like clone would but without
/// cloning). Breaks ownership rules and is only used in the context of function
/// contracts where we can structurally guarantee the use is safe.
struct UntrackedDeref;

impl GotocHook for UntrackedDeref {
    fn hook_applies(
        &self,
        _tcx: TyCtxt,
        _instance: Instance,
        _instance_name: &str,
        _kani_tool_attr: Option<&String>,
    ) -> bool {
        unreachable!("{UNEXPECTED_CALL}")
    }

    fn handle(
        &self,
        gcx: &mut GotocCtx,
        _instance: Instance,
        mut fargs: Vec<Expr>,
        assign_to: &Place,
        _target: Option<BasicBlockIdx>,
        span: Span,
    ) -> Stmt {
        assert_eq!(
            fargs.len(),
            1,
            "Invariant broken. `untracked_deref` should only be given one argument. \
            This function should only be called from code generated by kani macros, \
            as such this is likely a code-generation error."
        );
        let loc = gcx.codegen_span_stable(span);
        Stmt::block(
            vec![Stmt::assign(
                unwrap_or_return_codegen_unimplemented_stmt!(
                    gcx,
                    gcx.codegen_place_stable(assign_to, loc)
                )
                .goto_expr,
                fargs.pop().unwrap().dereference(),
                loc,
            )],
            loc,
        )
    }
}

struct InitContracts;

/// CBMC contracts currently has a limitation where `free` has to be in scope.
/// However, if there is no dynamic allocation in the harness, slicing removes `free` from the
/// scope.
///
/// Thus, this function will basically translate into:
/// ```c
/// // This is a no-op.
/// free(NULL);
/// ```
impl GotocHook for InitContracts {
    fn hook_applies(
        &self,
        _tcx: TyCtxt,
        _instance: Instance,
        _instance_name: &str,
        _kani_tool_attr: Option<&String>,
    ) -> bool {
        unreachable!("{UNEXPECTED_CALL}")
    }

    fn handle(
        &self,
        gcx: &mut GotocCtx,
        _instance: Instance,
        fargs: Vec<Expr>,
        _assign_to: &Place,
        target: Option<BasicBlockIdx>,
        span: Span,
    ) -> Stmt {
        assert_eq!(fargs.len(), 0,);
        let loc = gcx.codegen_span_stable(span);
        Stmt::block(
            vec![
                BuiltinFn::Free
                    .call(vec![Expr::pointer_constant(0, Type::void_pointer())], loc)
                    .as_stmt(loc),
                Stmt::goto(bb_label(target.unwrap()), loc),
            ],
            loc,
        )
    }
}

/// A loop contract register function call is assumed to be
/// 1. of form `kani_register_loop_contract(inv)` where `inv`
///    is the closure wrapping loop invariants
/// 2. is the last statement in some loop, so that its `target`` is
///    the head of the loop
///
/// Such call will be translate to
/// ```c
/// goto target
/// ```
/// with loop invariants (call to the register function) annotated as
/// a named sub of the `goto`.
pub struct LoopInvariantRegister;

impl GotocHook for LoopInvariantRegister {
    fn hook_applies(
        &self,
        _tcx: TyCtxt,
        _instance: Instance,
        _instance_name: &str,
        kani_tool_attr: Option<&String>,
    ) -> bool {
        kani_tool_attr.is_some_and(|marker| marker == "kani_register_loop_contract")
    }

    fn handle(
        &self,
        gcx: &mut GotocCtx,
        instance: Instance,
        fargs: Vec<Expr>,
        assign_to: &Place,
        target: Option<BasicBlockIdx>,
        span: Span,
    ) -> Stmt {
        let loc = gcx.codegen_span_stable(span);
        let func_exp = gcx.codegen_func_expr(instance, loc);

        gcx.has_loop_contracts = true;

        if gcx.queries.args().unstable_features.iter().any(|arg| arg == "loop-contracts") {
            // When loop-contracts is enabled, codegen
            // free(0)
            // goto target --- with loop contracts annotated.

            let mut stmt = Stmt::goto(bb_label(target.unwrap()), loc)
                .with_loop_contracts(func_exp.call(fargs).cast_to(Type::CInteger(CIntType::Bool)));
            let current_fn = gcx.current_fn().instance_stable();
            if let Some(mut assigns) = gcx.loop_modifies.remove(&(current_fn, instance)) {
                // The user wrote a loop modifies clause, possibly without any target. Add the
                // locals that the loop contract transformation makes live across iterations of
                // this loop, which the user cannot name (without a user clause, CBMC infers the
                // clause instead).
                let generated =
                    gcx.transformer.generated_loop_modifies(current_fn, instance).to_vec();
                assigns.extend(generated.into_iter().map(|local| gcx.codegen_local(local, loc)));
                if assigns.is_empty() {
                    // The clause has no target (e.g. `#[kani::loop_modifies()]`, or only targets
                    // of zero size). CBMC infers the write set of a loop whose assigns clause has
                    // no target, so use an object that no code writes as the only target instead.
                    let nothing = gcx.ensure_global_var(
                        "__kani_loop_assigns_nothing",
                        false,
                        Type::unsigned_int(8),
                        loc,
                    );
                    assigns.push(nothing.to_expr());
                }
                stmt = stmt.with_loop_modifies(assigns);
            }
            // The decreases clause of this loop, if any, was attached to the head of the loop,
            // which is the target of this latch (see `codegen_block`).
            if let Some(decreases) =
                gcx.current_fn_mut().loop_decreases_mut().by_head.remove(&target.unwrap())
            {
                stmt = stmt.with_loop_decreases(decreases.measure);
            }

            // Add `free(0)` to make sure the body of `free` won't be dropped to
            // satisfy the requirement of DFCC.
            Stmt::block(
                vec![
                    BuiltinFn::Free
                        .call(vec![Expr::pointer_constant(0, Type::void_pointer())], loc)
                        .as_stmt(loc),
                    stmt,
                ],
                loc,
            )
        } else {
            // When loop-contracts is not enabled, codegen
            // assign_to = true
            // goto target
            // Discard any decreases clause since it won't be checked without
            // the loop-contracts flag.
            gcx.current_fn_mut().loop_decreases_mut().pending = None;
            Stmt::block(
                vec![
                    unwrap_or_return_codegen_unimplemented_stmt!(
                        gcx,
                        gcx.codegen_place_stable(assign_to, loc)
                    )
                    .goto_expr
                    .assign(Expr::c_true(), loc),
                    Stmt::goto(bb_label(target.unwrap()), loc).with_loop_contracts(
                        func_exp.call(fargs).cast_to(Type::CInteger(CIntType::Bool)),
                    ),
                ],
                loc,
            )
        }
    }
}

/// Lower `kani::slice_validity_assume::<T>(ptr, len)` (KaniHook::SliceValidityAssume) to a
/// quantified assumption constraining every element's raw bits to `T`'s layout niche:
/// `assume(forall i. i < len ==> lo <= *(uN*)ptr + i <= hi)` (wrapping ranges use `||`).
/// A no-op for element types without a niche (every bit pattern valid).
///
/// This is lowered directly to pure goto expressions rather than through `kani::forall!`:
/// the closure-based quantifier lowering cannot substitute bodies containing checked
/// arithmetic or bounds checks (it falls back to an unconstrained predicate), whereas the
/// expressions built here are side-effect-free by construction.
struct SliceValidityAssume;
impl GotocHook for SliceValidityAssume {
    fn hook_applies(
        &self,
        _tcx: TyCtxt,
        _instance: Instance,
        _instance_name: &str,
        _kani_tool_attr: Option<&String>,
    ) -> bool {
        unreachable!("{UNEXPECTED_CALL}")
    }

    fn handle(
        &self,
        gcx: &mut GotocCtx,
        instance: Instance,
        mut fargs: Vec<Expr>,
        _assign_to: &Place,
        target: Option<BasicBlockIdx>,
        span: Span,
    ) -> Stmt {
        assert_eq!(fargs.len(), 2);
        let loc = gcx.codegen_span_stable(span);
        let target = target.unwrap();
        let goto_target = Stmt::goto(bb_label(target), loc);

        let elem_ty = instance.args().0[0].expect_ty().to_owned();
        let Some(niche) = crate::kani_middle::scalar_niche(gcx.tcx, elem_ty) else {
            // Every bit pattern is valid: nothing to assume.
            return goto_target;
        };
        let len = fargs.remove(1);
        let ptr = fargs.remove(0);

        // Fresh quantified variable of the same type as `len`.
        let base_name = "kani_slice_validity_var".to_string();
        let mut counter = 0;
        let mut unique_name = format!("{base_name}_{counter}");
        while gcx.symbol_table.lookup(&unique_name).is_some() {
            counter += 1;
            unique_name = format!("{base_name}_{counter}");
        }
        let qvar = {
            let sym =
                GotoSymbol::variable(unique_name.clone(), unique_name, len.typ().clone(), loc);
            gcx.symbol_table.insert(sym.clone());
            sym.to_expr()
        };

        // CBMC's quantifier handling binds byte-granularity dereferences reliably, but not
        // wider ones (byte_extract at a symbolic index under a forall does not propagate),
        // so the validity predicate is expressed over bytes:
        // - 8-bit niches (bool, u8-based ranged types): direct range check on the byte;
        // - NonZero-style niches (excluded zero, full top): OR over "some byte nonzero".
        // Wider general ranges are not byte-decomposable this simply; the element classifier
        // (kani_middle::slice_elem_unbounded_ok) never routes such types to this hook.
        let byte_ty = Type::unsigned_int(8u64);
        let byte_ptr = ptr.clone().cast_to(byte_ty.clone().to_pointer());
        let valid = if niche.bits == 8 {
            let elem = byte_ptr.plus(qvar.clone()).dereference();
            let lo = Expr::int_constant(niche.start, byte_ty.clone());
            let hi = Expr::int_constant(niche.end, byte_ty.clone());
            if niche.start <= niche.end {
                lo.le(elem.clone()).and(elem.le(hi))
            } else {
                lo.le(elem.clone()).or(elem.le(hi))
            }
        } else {
            unreachable!(
                "slice_validity_assume: element type with non-byte-decomposable niche                  should have been rejected by the classifier"
            )
        };
        let domain = qvar.clone().lt(len).implies(valid);
        let quantified = Expr::forall_expr(Type::Bool, qvar, domain);

        Stmt::block(vec![gcx.codegen_assume(quantified, loc), goto_target], loc)
    }
}

struct Forall;
struct Exists;

#[derive(Debug, Clone, Copy)]
enum QuantifierKind {
    ForAll,
    Exists,
}

impl GotocHook for Forall {
    fn hook_applies(
        &self,
        _tcx: TyCtxt,
        _instance: Instance,
        _instance_name: &str,
        _kani_tool_attr: Option<&String>,
    ) -> bool {
        unreachable!("{UNEXPECTED_CALL}")
    }

    fn handle(
        &self,
        gcx: &mut GotocCtx,
        instance: Instance,
        fargs: Vec<Expr>,
        assign_to: &Place,
        target: Option<BasicBlockIdx>,
        span: Span,
    ) -> Stmt {
        handle_quantifier(gcx, instance, fargs, assign_to, target, span, QuantifierKind::ForAll)
    }
}

impl GotocHook for Exists {
    fn hook_applies(
        &self,
        _tcx: TyCtxt,
        _instance: Instance,
        _instance_name: &str,
        _kani_tool_attr: Option<&String>,
    ) -> bool {
        unreachable!("{UNEXPECTED_CALL}")
    }

    fn handle(
        &self,
        gcx: &mut GotocCtx,
        instance: Instance,
        fargs: Vec<Expr>,
        assign_to: &Place,
        target: Option<BasicBlockIdx>,
        span: Span,
    ) -> Stmt {
        handle_quantifier(gcx, instance, fargs, assign_to, target, span, QuantifierKind::Exists)
    }
}

fn handle_quantifier(
    gcx: &mut GotocCtx,
    instance: Instance,
    fargs: Vec<Expr>,
    assign_to: &Place,
    target: Option<BasicBlockIdx>,
    span: Span,
    quantifier_kind: QuantifierKind,
) -> Stmt {
    let loc = gcx.codegen_span_stable(span);
    // The predicate becomes part of a pure expression, which needs its body: `kani::forall!` and
    // `kani::exists!` always pass a closure. A function pointer could be anything at runtime.
    if find_closure_instance(&instance).is_none() {
        let predicate_ty = instance.args().0.last().and_then(|arg| arg.ty().copied());
        return gcx.codegen_unimplemented_stmt(
            &format!(
                "a quantifier whose predicate is not a closure (found `{}`)",
                predicate_ty.map_or_else(|| "?".to_string(), |ty| ty.to_string())
            ),
            loc,
            "https://github.com/model-checking/kani/issues/new/choose",
        );
    }
    let target = target.unwrap();
    let lower_bound = &fargs[0];
    let upper_bound = &fargs[1];

    // Warn when quantifier range is large or unbounded, since SAT solvers
    // (the default backend) expand quantifiers into conjunctions/disjunctions
    // over every value in the range. For unbounded quantifiers over usize,
    // this means 2^64 terms, which will exhaust memory or diverge silently.
    warn_large_quantifier_range(gcx, lower_bound, upper_bound, span, &quantifier_kind);

    // Create a fresh quantified variable.
    let base_name = "kani_quantified_var".to_string();
    let mut counter = 0;
    let mut unique_name = format!("{base_name}_{counter}");
    while gcx.symbol_table.lookup(&unique_name).is_some() {
        counter += 1;
        unique_name = format!("{base_name}_{counter}");
    }
    let new_variable_expr = {
        let new_symbol =
            GotoSymbol::variable(unique_name.clone(), unique_name, lower_bound.typ().clone(), loc);
        gcx.quantifier_spans
            .insert(new_symbol.name, rustc_internal::internal(gcx.tcx, span).source_callsite());
        gcx.symbol_table.insert(new_symbol.clone());
        new_symbol.to_expr()
    };

    // Build the predicate as a pure expression by substituting the closure
    // parameter with the quantified variable. This avoids generating function
    // calls inside the quantifier body, which CBMC rejects as side effects.
    // Falls back to a closure function call (resolved by the handle_quantifiers
    // post-pass) when the predicate contains StatementExpression nodes that
    // substitute_symbol cannot recurse into.
    let predicate_expr =
        match build_quantifier_predicate(gcx, &instance, &fargs[2], &new_variable_expr, span) {
            Some(expr) => expr,
            None => {
                // CBMC #9189 can misinterpret existential statement-expression predicates.
                if !gcx.queries.args().ub_check.is_empty()
                    && matches!(quantifier_kind, QuantifierKind::Exists)
                {
                    utils::span_err(gcx.tcx, span, QUANTIFIER_EXISTS_FALLBACK_ERROR.into());
                    gcx.tcx.dcx().abort_if_errors();
                    unreachable!("rustc should have aborted after the quantifier fallback error");
                }
                // Fallback: emit a closure function call for the post-pass to inline.
                let closure_call_expr = find_closure_call_expr(&instance, gcx, loc)
                    .unwrap_or_else(|| unreachable!("Failed to find closure call expression"));
                let predicate = if fargs[2].is_symbol() {
                    Expr::address_of(fargs[2].clone())
                } else {
                    let predicate_ty = fargs[2].typ().clone().to_pointer();
                    Expr::nondet(predicate_ty)
                };
                closure_call_expr.call(vec![predicate, new_variable_expr.clone()])
            }
        };

    let lower_bound_comparison = lower_bound.clone().le(new_variable_expr.clone());
    let upper_bound_comparison = new_variable_expr.clone().lt(upper_bound.clone());
    let range = lower_bound_comparison.and(upper_bound_comparison);
    let definedness = codegen_quantifier_definedness(gcx, &instance, &fargs, loc);

    let quantifier_expr = match quantifier_kind {
        QuantifierKind::ForAll => {
            let domain = range.implies(predicate_expr);
            Expr::forall_expr(Type::Bool, new_variable_expr, domain)
        }
        QuantifierKind::Exists => {
            let domain = range.and(predicate_expr);
            Expr::exists_expr(Type::Bool, new_variable_expr, domain)
        }
    };

    let assign =
        unwrap_or_return_codegen_unimplemented_stmt!(gcx, gcx.codegen_place_stable(assign_to, loc))
            .goto_expr
            .assign(quantifier_expr.cast_to(Type::CInteger(CIntType::Bool)), loc);
    Stmt::block(
        definedness.into_iter().chain([assign, Stmt::goto(bb_label(target), loc)]).collect(),
        loc,
    )
}

/// In code that may run in a clause evaluation, a call of the predicate of a quantifier on a
/// nondeterministic value of its range, before the quantified expression.
///
/// The code that a clause runs must be defined and must not assume a condition that may not
/// hold, which codegen checks in that code (see `codegen_panic_in_clause_code`). The quantified
/// expression keeps the value of the predicate, but not the checks of its code, such as a
/// division by zero, a failed `assert!` or a `kani::assume`. The call runs that code with its
/// checks, so a clause fails if they fail for some value of the range. The call changes no memory
/// of the program: `ClauseEffectPass` rejects an effect in the code of a quantifier predicate.
/// Without checks in the predicate (no assertion, assumption or call), there is nothing to keep.
fn codegen_quantifier_definedness(
    gcx: &mut GotocCtx,
    instance: &Instance,
    fargs: &[Expr],
    loc: Location,
) -> Option<Stmt> {
    gcx.clause_depth_in_clause_code()?;
    let closure = find_closure_instance(instance)?;
    let body = match &gcx.symbol_table.lookup(closure.mangled_name())?.value {
        SymbolValues::Stmt(stmt) => stmt.clone(),
        _ => return None,
    };
    if !scan_quantifier_statement(&body, QuantifierScan::MayDiscard) {
        return None;
    }
    let (lower_bound, upper_bound, predicate) = (&fargs[0], &fargs[1], &fargs[2]);
    let typ = lower_bound.typ().clone();
    let (value, value_decl) = gcx.decl_temp_variable(typ.clone(), Some(Expr::nondet(typ)), loc);
    let mut stmts = vec![value_decl];
    let env = if predicate.is_symbol() {
        predicate.clone().address_of()
    } else {
        let (env, env_decl) =
            gcx.decl_temp_variable(predicate.typ().clone(), Some(predicate.clone()), loc);
        stmts.push(env_decl);
        env.address_of()
    };
    let call = gcx.codegen_func_expr(closure, loc).call(vec![env, value.clone()]).as_stmt(loc);
    let in_range = lower_bound.clone().le(value.clone()).and(value.lt(upper_bound.clone()));
    stmts.push(in_range.if_then_else(call, None, loc));
    Some(Stmt::block(stmts, loc))
}

/// Build a pure expression for the quantifier predicate by looking up the
/// closure's codegen'd body and substituting its parameter with the quantified
/// variable. This produces a side-effect-free expression that CBMC can handle
/// directly, including in nested quantifier contexts.
///
/// Returns `None` if the substituted expression still contains side effects
/// (e.g., `StatementExpression` from checked arithmetic or function calls),
/// signaling the caller to fall back to the closure function call approach.
fn build_quantifier_predicate(
    gcx: &mut GotocCtx,
    instance: &Instance,
    closure_arg: &Expr,
    quantified_var: &Expr,
    span: Span,
) -> Option<Expr> {
    // Find the closure instance from the generic args.
    let closure_instance = find_closure_instance(instance)
        .unwrap_or_else(|| unreachable!("Failed to find closure instance for quantifier"));

    // Look up the closure's codegen'd function body in the symbol table.
    let closure_name = closure_instance.mangled_name();
    let closure_body = gcx
        .symbol_table
        .lookup(&closure_name)
        .and_then(|sym| match &sym.value {
            SymbolValues::Stmt(stmt) => Some(stmt.clone()),
            _ => None,
        })
        .or_else(|| {
            // If the closure hasn't been codegen'd yet, codegen it now.
            // SAFETY: We save and restore `current_fn` because `codegen_function`
            // sets it internally. Without this, the outer function's context would
            // be lost. This is safe because `codegen_function` only reads/writes
            // the symbol table and `current_fn` — no other GotocCtx state is
            // affected by the temporary `None` value during the inner codegen.
            let saved_fn = gcx.current_fn.take();
            gcx.codegen_function(closure_instance);
            gcx.current_fn = saved_fn;
            gcx.symbol_table.lookup(&closure_name).and_then(|sym| match &sym.value {
                SymbolValues::Stmt(stmt) => Some(stmt.clone()),
                _ => None,
            })
        })
        .unwrap_or_else(|| unreachable!("Failed to codegen closure for quantifier"));

    // Do not newly admit nested predicates by discarding checks, even without extra UB flags.
    let may_discard_checks = scan_quantifier_statement(&closure_body, QuantifierScan::MayDiscard);
    if may_discard_checks && let ExprValue::Symbol { identifier } = quantified_var.value() {
        gcx.checked_quantifiers.insert(*identifier);
    }
    if scan_quantifier_statement(
        &closure_body,
        QuantifierScan::Nested {
            checked_variables: &gcx.checked_quantifiers,
            parent_has_checks: may_discard_checks,
        },
    ) {
        utils::span_err(gcx.tcx, span, QUANTIFIER_NESTED_CHECK_ERROR.into());
        gcx.tcx.dcx().abort_if_errors();
        unreachable!("rustc should have aborted after the nested quantifier check error");
    }

    // Extra UB checks are statements; extracting only the return expression would discard them.
    if !gcx.queries.args().ub_check.is_empty() && has_quantifier_safety_check(&closure_body) {
        utils::span_err(gcx.tcx, span, QUANTIFIER_SAFETY_CHECK_ERROR.into());
        gcx.tcx.dcx().abort_if_errors();
    }

    // Preserve calls even if their result is unused, so the post-pass can check their bodies.
    if !gcx.queries.args().ub_check.is_empty()
        && scan_quantifier_statement(&closure_body, QuantifierScan::CallsOrSafety)
    {
        return None;
    }

    // Get the closure's parameter symbols.
    let parameters = gcx
        .symbol_table
        .lookup_parameters(&closure_name)
        .unwrap_or_else(|| unreachable!("Failed to find closure parameters"));

    // The closure signature is (closure_env_ref, param) -> bool.
    // parameters[0] = closure environment reference (&self)
    // parameters[1] = the quantified variable parameter
    if parameters.len() != 2 {
        let msg = format!(
            "Quantifier closure has {} parameters (expected 2). \
             The quantifier predicate will evaluate to false.",
            parameters.len()
        );
        gcx.tcx.dcx().warn(msg);
        return None;
    }
    let env_param = parameters[0];
    let var_param = parameters[1];

    // Extract the return expression from the closure body. If the body cannot be
    // folded into a pure expression (e.g., it contains loops, pointer writes, or
    // function calls), return `None` to use the fallback closure-call path.
    let return_expr = extract_return_expr(&closure_body, &gcx.symbol_table)?;

    debug!(?env_param, ?var_param, ?return_expr, "quantifier predicate substitution");

    // Build the closure environment expression (address of the closure arg).
    let env_expr = if closure_arg.is_symbol() {
        Expr::address_of(closure_arg.clone())
    } else {
        let predicate_ty = closure_arg.typ().clone().to_pointer();
        Expr::nondet(predicate_ty)
    };

    // Substitute: replace the var parameter with the quantified variable,
    // and the env parameter with the closure environment.
    // substitute_symbol does NOT recurse into StatementExpression nodes,
    // so if the closure body contains checked arithmetic or function calls
    // that produce StatementExpression, the result will still have side effects.
    // In that case, return None to signal the caller to use the fallback path.
    // An outer quantified variable can itself be a field of a nested closure's capture.
    let result = return_expr
        .substitute_quantifier_capture(&var_param, quantified_var, &gcx.symbol_table)
        .0
        .substitute_quantifier_capture(&env_param, &env_expr, &gcx.symbol_table)
        .0;

    if result.is_side_effect() { None } else { Some(result) }
}

const QUANTIFIER_NESTED_CHECK_ERROR: &str =
    "nested quantifier predicates containing checks or function calls are not supported";

const QUANTIFIER_EXISTS_FALLBACK_ERROR: &str =
    "existential quantifier predicates requiring fallback are not supported with extra UB checks";

pub(crate) const QUANTIFIER_SAFETY_CHECK_ERROR: &str = "quantifier predicates containing safety checks are not supported with -Z valid-value-checks or -Z uninit-checks";

// Walk local syntax, including statements embedded in expressions. Callee bodies are
// checked separately when the quantifier post-pass inlines them.
pub(crate) fn has_quantifier_safety_check(stmt: &Stmt) -> bool {
    scan_quantifier_statement(stmt, QuantifierScan::Safety)
}

#[derive(Clone, Copy)]
enum QuantifierScan<'a> {
    Safety,
    CallsOrSafety,
    MayDiscard,
    Nested { checked_variables: &'a HashSet<InternedString>, parent_has_checks: bool },
}

fn scan_quantifier_statement(stmt: &Stmt, scan: QuantifierScan<'_>) -> bool {
    let has_stmt = |stmt: &Stmt| scan_quantifier_statement(stmt, scan);
    let has_expr = |expr: &Expr| scan_quantifier_expr(expr, scan);
    match stmt.body() {
        StmtBody::Assert { cond, property_class, .. } => {
            let matches_class = match scan {
                QuantifierScan::Nested { .. } => false,
                QuantifierScan::MayDiscard => {
                    *property_class != PropertyClass::ReachabilityCheck.as_str()
                        && *property_class != PropertyClass::CodeCoverage.as_str()
                }
                QuantifierScan::Safety | QuantifierScan::CallsOrSafety => [
                    PropertyClass::SafetyCheck,
                    PropertyClass::ArithmeticOverflow,
                    PropertyClass::ExactDiv,
                    PropertyClass::FiniteCheck,
                ]
                .into_iter()
                .any(|class| *property_class == class.as_str()),
            };
            matches_class || has_expr(cond)
        }
        StmtBody::Assign { lhs, rhs } => has_expr(lhs) || has_expr(rhs),
        StmtBody::Assume { cond } => matches!(scan, QuantifierScan::MayDiscard) || has_expr(cond),
        StmtBody::Block(stmts) | StmtBody::AtomicBlock(stmts) => stmts.iter().any(has_stmt),
        StmtBody::Dead(expr) | StmtBody::Expression(expr) => has_expr(expr),
        StmtBody::Decl { lhs, value } => has_expr(lhs) || value.as_ref().is_some_and(has_expr),
        StmtBody::Label { body, .. } => has_stmt(body),
        StmtBody::While { cond, body } => has_expr(cond) || has_stmt(body),
        StmtBody::Ifthenelse { i, t, e } => {
            has_expr(i) || has_stmt(t) || e.as_ref().is_some_and(has_stmt)
        }
        StmtBody::For { init, cond, update, body } => {
            has_expr(cond) || [init, update, body].into_iter().any(has_stmt)
        }
        StmtBody::FunctionCall { lhs, function, arguments } => {
            matches!(scan, QuantifierScan::CallsOrSafety | QuantifierScan::MayDiscard)
                || lhs.as_ref().is_some_and(has_expr)
                || has_expr(function)
                || arguments.iter().any(has_expr)
        }
        StmtBody::Goto { loop_invariants, loop_modifies, loop_decreases, .. } => {
            loop_invariants.as_ref().is_some_and(has_expr)
                || loop_modifies.as_ref().is_some_and(|targets| targets.iter().any(has_expr))
                || loop_decreases.as_ref().is_some_and(has_expr)
        }
        StmtBody::Return(value) => value.as_ref().is_some_and(has_expr),
        StmtBody::Switch { control, cases, default } => {
            has_expr(control)
                || cases.iter().any(|case| has_expr(case.case()) || has_stmt(case.body()))
                || default.as_ref().is_some_and(has_stmt)
        }
        StmtBody::Break | StmtBody::Continue | StmtBody::Skip => false,
    }
}

fn scan_quantifier_expr(expr: &Expr, scan: QuantifierScan<'_>) -> bool {
    use ExprValue::*;
    let has_expr = |expr: &Expr| scan_quantifier_expr(expr, scan);
    match expr.value() {
        StatementExpression { statements, .. } => {
            statements.iter().any(|stmt| scan_quantifier_statement(stmt, scan))
        }
        AddressOf(e)
        | ArrayOf { elem: e }
        | ByteExtract { e, .. }
        | Dereference(e)
        | Member { lhs: e, .. }
        | SelfOp { e, .. }
        | Typecast(e)
        | Union { value: e, .. }
        | UnOp { e, .. } => has_expr(e),
        Array { elems } | Vector { elems } | Struct { values: elems } => elems.iter().any(has_expr),
        Assign { left: lhs, right: rhs }
        | BinOp { lhs, rhs, .. }
        | Index { array: lhs, index: rhs }
        | ReadOk { ptr: lhs, size: rhs } => has_expr(lhs) || has_expr(rhs),
        Forall { variable, domain } | Exists { variable, domain } => {
            let nested_check =
                if let QuantifierScan::Nested { checked_variables, parent_has_checks } = scan {
                    parent_has_checks
                        || matches!(variable.value(), Symbol { identifier }
                        if checked_variables.contains(identifier))
                } else {
                    false
                };
            nested_check || has_expr(variable) || has_expr(domain)
        }
        If { c, t, e } => has_expr(c) || has_expr(t) || has_expr(e),
        FunctionCall { function, arguments } => {
            matches!(scan, QuantifierScan::CallsOrSafety | QuantifierScan::MayDiscard)
                || has_expr(function)
                || arguments.iter().any(has_expr)
        }
        ShuffleVector { vector1, vector2, indexes } => {
            has_expr(vector1) || has_expr(vector2) || indexes.iter().any(has_expr)
        }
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
        | EmptyUnion => false,
    }
}

/// Get the closure's function pointer expression for use in a function call.
/// This is the fallback path when direct substitution cannot produce a
/// side-effect-free predicate expression.
/// Threshold above which a quantifier range is considered too large for SAT
/// solvers. SAT-based backends expand quantifiers into one term per value in
/// the range, so anything beyond this is likely to cause memory exhaustion or
/// silent divergence. The value 1000 is chosen as a conservative default that
/// covers most practical quantifier ranges while catching accidental unbounded
/// or excessively large ranges.
const QUANTIFIER_RANGE_WARN_THRESHOLD: u64 = 1000;

/// Emit a compile-time warning when a quantifier's range is statically known
/// to be large or unbounded. This catches the common mistake of writing
/// `forall!(|i| ...)` (which expands over all 2^64 usize values) without
/// selecting an SMT solver.
///
/// Only fires when **both** bounds resolve to compile-time integer constants.
/// Bounded quantifiers (`forall!(|i in (lo, hi)| ...)`) use `let` bindings
/// for type coercion, which hides the constants from codegen — so this
/// currently only detects unbounded quantifiers in practice.
fn warn_large_quantifier_range(
    gcx: &GotocCtx,
    lower_bound: &Expr,
    upper_bound: &Expr,
    span: Span,
    quantifier_kind: &QuantifierKind,
) {
    let lo = unwrap_to_constant(gcx, lower_bound, 0);
    let hi = unwrap_to_constant(gcx, upper_bound, 0);
    if let (Some(lo), Some(hi)) = (lo, hi)
        // If hi <= lo the range is empty/inverted; no expansion happens, so no warning needed.
        && hi > lo
    {
        let range_size = &hi - &lo;
        let threshold = num::BigInt::from(QUANTIFIER_RANGE_WARN_THRESHOLD);
        if range_size > threshold {
            let kind = match quantifier_kind {
                QuantifierKind::ForAll => "forall",
                QuantifierKind::Exists => "exists",
            };
            // usize::MAX - usize::MIN = u64::MAX - 1 on 64-bit targets; treat
            // anything in this ballpark as effectively unbounded.
            let near_max = num::BigInt::from(u64::MAX) - num::BigInt::from(1u64);
            let size_str = if range_size >= near_max {
                "unbounded (~2^64)".to_string()
            } else {
                format!("{range_size}")
            };
            let internal_span = rustc_internal::internal(gcx.tcx, span);
            gcx.tcx.dcx().span_warn(
                internal_span,
                format!(
                    "`kani::{kind}` has an {size_str} range; \
                     SAT solvers (the default backend) expand quantifiers \
                     over every value and may exhaust memory or diverge. \
                     Consider adding tighter bounds or using an SMT solver \
                     (`#[kani::solver(z3)]` or `--solver z3`)."
                ),
            );
        }
    }
}

/// Maximum recursion depth for `unwrap_to_constant` to guard against cycles.
const MAX_UNWRAP_DEPTH: u8 = 5;

/// Unwrap typecasts and symbol references to extract an integer constant.
fn unwrap_to_constant(gcx: &GotocCtx, expr: &Expr, depth: u8) -> Option<num::BigInt> {
    if depth > MAX_UNWRAP_DEPTH {
        return None;
    }
    expr.int_constant_value().or_else(|| match expr.value() {
        cbmc::goto_program::ExprValue::Typecast(inner) => unwrap_to_constant(gcx, inner, depth + 1),
        cbmc::goto_program::ExprValue::Symbol { identifier } => {
            gcx.symbol_table.lookup(*identifier).and_then(|sym| match &sym.value {
                SymbolValues::Expr(init) => unwrap_to_constant(gcx, init, depth + 1),
                _ => None,
            })
        }
        _ => None,
    })
}

fn find_closure_call_expr(instance: &Instance, gcx: &mut GotocCtx, loc: Location) -> Option<Expr> {
    for arg in instance.args().0.iter() {
        let arg_ty = arg.ty()?;
        let kind = arg_ty.kind();
        let arg_kind = kind.rigid()?;

        if let RigidTy::Closure(def_id, args) = arg_kind {
            let instance_closure =
                Instance::resolve_closure(*def_id, args, ClosureKind::Fn).ok()?;
            return Some(gcx.codegen_func_expr(instance_closure, loc));
        }
    }
    None
}

/// Find the closure Instance from the quantifier function's generic args.
fn find_closure_instance(instance: &Instance) -> Option<Instance> {
    for arg in instance.args().0.iter() {
        let arg_ty = arg.ty()?;
        let kind = arg_ty.kind();
        let arg_kind = kind.rigid()?;
        if let RigidTy::Closure(def_id, args) = arg_kind {
            return Instance::resolve_closure(*def_id, args, ClosureKind::Fn).ok();
        }
    }
    None
}

/// Extract the return expression from a closure body by symbolically evaluating
/// its acyclic GOTO CFG into a pure expression (using conditional expressions
/// for `if`, `&&`, `||`, and `match` branches) with join-point merging so
/// sequential branches (`(a && b) == (c && d)`) do not duplicate downstream code.
///
/// Returns `None` if the reachable CFG contains cycles, unsupported statements
/// (such as function calls or writes to non-symbol places), side-effecting
/// branch conditions, or unresolved local variables, signaling the caller to
/// fall back to the closure-call path.
fn extract_return_expr(stmt: &Stmt, symbol_table: &SymbolTable) -> Option<Expr> {
    let cfg = build_quantifier_cfg(stmt)?;
    let topo = quantifier_cfg_topo_order(&cfg)?;

    let mut incoming: Vec<Vec<QuantifierState>> = vec![Vec::new(); cfg.blocks.len()];
    incoming[0].push(QuantifierState { guard: Vec::new(), env: HashMap::new() });

    let mut returns: Vec<(Vec<GuardAtom>, Expr)> = Vec::new();
    let mut declared_locals: HashSet<InternedString> = HashSet::new();
    let mut next_id: u64 = 1;

    for &block_id in &topo {
        let edges = std::mem::take(&mut incoming[block_id]);
        if edges.is_empty() {
            continue;
        }
        let state = merge_quantifier_states(edges, &mut next_id)?;
        let fallthrough = (block_id + 1 < cfg.blocks.len()).then_some(block_id + 1);
        eval_quantifier_stmts(
            &cfg.blocks[block_id],
            fallthrough,
            state,
            &cfg.label_to_block,
            &mut incoming,
            &mut returns,
            &mut declared_locals,
            &mut next_id,
            symbol_table,
        )?;
    }

    let final_expr = merge_quantifier_returns(returns)?;
    if expr_contains_any_symbol(&final_expr, &declared_locals) {
        return None;
    }
    Some(final_expr)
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
            if !blocks.last().unwrap().is_empty() {
                blocks.push(Vec::new());
            }
            let block_id = blocks.len() - 1;
            if label_to_block.insert(*label, block_id).is_some() {
                return None;
            }
            flatten_into_blocks(body, blocks, label_to_block)?;
        }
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
        return Some(returns.pop().unwrap().1);
    }
    let prefix_len = common_guard_prefix_len(returns.iter().map(|(g, _)| g.as_slice()));
    let mut acc = returns.last().unwrap().1.clone();
    for idx in (0..returns.len() - 1).rev() {
        let rel_cond = conjoin_guard_atoms(&returns[idx].0[prefix_len..]);
        acc = combine_quantifier_branches(rel_cond, returns[idx].1.clone(), acc)?;
    }
    Some(acc)
}

/// Substitute all currently bound local symbols in `expr`.
fn resolve_quantifier_expr(
    expr: &Expr,
    env: &HashMap<InternedString, (Expr, u64)>,
    symbol_table: &SymbolTable,
) -> Expr {
    let mut result = expr.clone();
    for _ in 0..=env.len() {
        let mut changed = false;
        for (sym, (rhs, _)) in env {
            let (next, did_change) = result.substitute_quantifier_capture(sym, rhs, symbol_table);
            result = next;
            changed |= did_change;
        }
        if !changed {
            break;
        }
    }
    result
}

/// Build `cond ? then_expr : else_expr`, simplifying trivial cases and returning
/// `None` if branch types disagree.
fn combine_quantifier_branches(cond: Expr, then_expr: Expr, else_expr: Expr) -> Option<Expr> {
    if then_expr.typ() != else_expr.typ() {
        return None;
    }
    match cond.value() {
        ExprValue::BoolConstant(true) | ExprValue::CBoolConstant(true) => Some(then_expr),
        ExprValue::BoolConstant(false) | ExprValue::CBoolConstant(false) => Some(else_expr),
        _ => Some(cond.ternary(then_expr, else_expr)),
    }
}

/// Symbolically execute `stmts` starting from `state`, depositing outgoing
/// edges into `incoming` or return values into `returns`.
#[allow(clippy::too_many_arguments)]
fn eval_quantifier_stmts(
    stmts: &[&Stmt],
    fallthrough: Option<usize>,
    mut state: QuantifierState,
    label_to_block: &HashMap<InternedString, usize>,
    incoming: &mut [Vec<QuantifierState>],
    returns: &mut Vec<(Vec<GuardAtom>, Expr)>,
    declared_locals: &mut HashSet<InternedString>,
    next_id: &mut u64,
    symbol_table: &SymbolTable,
) -> Option<()> {
    for (idx, stmt) in stmts.iter().enumerate() {
        let rest = &stmts[idx + 1..];
        match stmt.body() {
            // Safety/UB checks and nested checks are validated in `build_quantifier_predicate`
            // before calling `extract_return_expr`; MIR `Assert` terminators (e.g. array
            // indexing bounds checks) emit `Assert` + `Assume` pairs before jumping.
            StmtBody::Skip
            | StmtBody::Dead(_)
            | StmtBody::Assert { .. }
            | StmtBody::Assume { .. } => {}
            StmtBody::Expression(expr) => {
                if expr.is_side_effect() {
                    return None;
                }
            }
            StmtBody::Decl { lhs, value } => {
                let ExprValue::Symbol { identifier } = lhs.value() else {
                    return None;
                };
                declared_locals.insert(*identifier);
                if let Some(val) = value {
                    let resolved = resolve_quantifier_expr(val, &state.env, symbol_table);
                    let ver = *next_id;
                    *next_id += 1;
                    state.env.insert(*identifier, (resolved, ver));
                } else {
                    state.env.remove(identifier);
                }
            }
            StmtBody::Assign { lhs, rhs } => {
                let ExprValue::Symbol { identifier } = lhs.value() else {
                    return None;
                };
                let resolved = resolve_quantifier_expr(rhs, &state.env, symbol_table);
                let ver = *next_id;
                *next_id += 1;
                state.env.insert(*identifier, (resolved, ver));
            }
            StmtBody::Return(Some(expr)) => {
                let resolved = resolve_quantifier_expr(expr, &state.env, symbol_table);
                returns.push((state.guard, resolved));
                return Some(());
            }
            StmtBody::Goto { dest, .. } => {
                let target = *label_to_block.get(dest)?;
                incoming[target].push(state);
                return Some(());
            }
            StmtBody::Block(inner) => {
                let mut combined: Vec<&Stmt> = Vec::with_capacity(inner.len() + rest.len());
                combined.extend(inner.iter());
                combined.extend_from_slice(rest);
                return eval_quantifier_stmts(
                    &combined,
                    fallthrough,
                    state,
                    label_to_block,
                    incoming,
                    returns,
                    declared_locals,
                    next_id,
                    symbol_table,
                );
            }
            StmtBody::Label { body, .. } => {
                let mut combined: Vec<&Stmt> = Vec::with_capacity(1 + rest.len());
                combined.push(body);
                combined.extend_from_slice(rest);
                return eval_quantifier_stmts(
                    &combined,
                    fallthrough,
                    state,
                    label_to_block,
                    incoming,
                    returns,
                    declared_locals,
                    next_id,
                    symbol_table,
                );
            }
            StmtBody::Ifthenelse { i, t, e } => {
                let cond_raw = resolve_quantifier_expr(i, &state.env, symbol_table);
                if cond_raw.is_side_effect() {
                    return None;
                }
                let cond = to_quantifier_bool(cond_raw)?;
                let branch_id = *next_id;
                *next_id += 1;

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
                eval_quantifier_stmts(
                    &then_stmts,
                    fallthrough,
                    then_state,
                    label_to_block,
                    incoming,
                    returns,
                    declared_locals,
                    next_id,
                    symbol_table,
                )?;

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
                return eval_quantifier_stmts(
                    &else_stmts,
                    fallthrough,
                    else_state,
                    label_to_block,
                    incoming,
                    returns,
                    declared_locals,
                    next_id,
                    symbol_table,
                );
            }
            StmtBody::Switch { control, cases, default } => {
                let ctrl = resolve_quantifier_expr(control, &state.env, symbol_table);
                if ctrl.is_side_effect() {
                    return None;
                }
                let branch_id = *next_id;
                *next_id += 1;
                let total_arms = cases.len() + 1;
                let mut default_cond: Option<Expr> = None;

                for (arm_idx, case) in cases.iter().enumerate() {
                    let case_val = resolve_quantifier_expr(case.case(), &state.env, symbol_table);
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
                    eval_quantifier_stmts(
                        &[case.body()],
                        None,
                        case_state,
                        label_to_block,
                        incoming,
                        returns,
                        declared_locals,
                        next_id,
                        symbol_table,
                    )?;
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
                return eval_quantifier_stmts(
                    &default_stmts,
                    fallthrough,
                    default_state,
                    label_to_block,
                    incoming,
                    returns,
                    declared_locals,
                    next_id,
                    symbol_table,
                );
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
    incoming[next_block].push(state);
    Some(())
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

/// The hooks of the code generation. `kani_functions` are the functions of the Kani library
/// (see `find_kani_functions`): a hook of the Kani library only applies to its own function.
pub fn fn_hooks(kani_functions: &HashMap<KaniFunction, FnDef>) -> GotocHooks {
    let kani_lib_hooks = [
        (KaniHook::Assert, Rc::new(Assert) as Rc<dyn GotocHook>),
        (KaniHook::Assume, Rc::new(Assume)),
        (KaniHook::SliceValidityAssume, Rc::new(SliceValidityAssume)),
        (KaniHook::Exists, Rc::new(Exists)),
        (KaniHook::Forall, Rc::new(Forall)),
        (KaniHook::Panic, Rc::new(Panic)),
        (KaniHook::PanicAssert, Rc::new(PanicAssert)),
        (KaniHook::Check, Rc::new(Check)),
        (KaniHook::Cover, Rc::new(Cover)),
        (KaniHook::InternalCover, Rc::new(InternalCover)),
        (KaniHook::AnyRaw, Rc::new(Nondet)),
        (KaniHook::SafetyCheck, Rc::new(SafetyCheck)),
        (KaniHook::SafetyCheckNoAssume, Rc::new(SafetyCheckNoAssume)),
        (KaniHook::IsAllocated, Rc::new(IsAllocated)),
        (KaniHook::IsEnforcedContractInstance, Rc::new(IsEnforcedContractInstance)),
        (KaniHook::PointerObject, Rc::new(PointerObject)),
        (KaniHook::PointerOffset, Rc::new(PointerOffset)),
        (KaniHook::UnsupportedCheck, Rc::new(UnsupportedCheck)),
        (KaniHook::UntrackedDeref, Rc::new(UntrackedDeref)),
        (KaniHook::InitContracts, Rc::new(InitContracts)),
        (KaniHook::FloatToIntInRange, Rc::new(FloatToIntInRange)),
        (KaniHook::ClauseEffectsEnter, Rc::new(ClauseHook::Enter)),
        (KaniHook::ClauseEffectsExit, Rc::new(ClauseHook::Exit)),
        (KaniHook::ClauseEffectsCheck, Rc::new(ClauseHook::Check)),
        (KaniHook::ClauseMarkOwned, Rc::new(ClauseHook::MarkOwned)),
        (KaniHook::ClauseWrite, Rc::new(ClauseHook::Write)),
        (KaniHook::ClauseDealloc, Rc::new(ClauseHook::Dealloc)),
        (KaniHook::ClauseForbid, Rc::new(ClauseHook::Forbid)),
        (KaniHook::ContractAssume, Rc::new(ContractAssume)),
    ];
    let kani_lib_hook_defs = kani_functions
        .iter()
        .filter_map(|(function, def)| match function {
            KaniFunction::Hook(hook) => Some((*hook, *def)),
            _ => None,
        })
        .collect();
    GotocHooks {
        kani_lib_hooks: HashMap::from(kani_lib_hooks),
        kani_lib_hook_defs,
        other_hooks: vec![
            Rc::new(Panic),
            Rc::new(RustAlloc),
            Rc::new(MemCmp),
            Rc::new(LoopInvariantRegister),
        ],
    }
}

pub struct GotocHooks {
    /// Match functions that are unique and defined in the Kani library, which we can prefetch
    /// using `KaniFunctions`.
    kani_lib_hooks: HashMap<KaniHook, Rc<dyn GotocHook>>,
    /// The function of the Kani library that each of these hooks replaces. A hook applies only
    /// to that function: a function of another crate that carries the same `kanitool::fn_marker`
    /// is an ordinary function, so that user code cannot produce, for example, the internal
    /// covers that kani-driver relies on to detect vacuous harnesses. A second function with the
    /// marker in the crate of the Kani library, which is `core` when Kani verifies the standard
    /// library, is a compile error (see `duplicate_kani_functions`).
    kani_lib_hook_defs: HashMap<KaniHook, FnDef>,
    /// Match functions that are not defined in the Kani library, which we cannot prefetch
    /// beforehand.
    other_hooks: Vec<Rc<dyn GotocHook>>,
}

impl GotocHooks {
    pub fn hook_applies(&self, tcx: TyCtxt, instance: Instance) -> Option<Rc<dyn GotocHook>> {
        let fn_attr = attributes::fn_marker(instance.def);
        if let Some(ref fn_attr) = fn_attr
            && let Some(KaniFunction::Hook(hook)) = try_get_kani_function(fn_attr)
            && self.kani_lib_hook_defs.get(&hook).map(|def| def.def_id())
                == Some(instance.def.def_id())
        {
            return Some(self.kani_lib_hooks[&hook].clone());
        }

        let instance_name = instance.name();
        let kani_tool_attr = fn_attr.as_ref();

        for h in &self.other_hooks {
            if h.hook_applies(tcx, instance, &instance_name, kani_tool_attr) {
                return Some(h.clone());
            }
        }
        None
    }
}

#[cfg(test)]
mod quantifier_safety_tests {
    use super::*;

    fn checked_expression(class: PropertyClass) -> Expr {
        let loc = Location::none();
        Expr::statement_expression(
            vec![
                Stmt::assert_false(class.as_str(), "test check", loc),
                Expr::bool_true().as_stmt(loc),
            ],
            Type::bool(),
            loc,
        )
    }

    #[test]
    fn quantifier_scanner_finds_nested_statement_expressions() {
        let loc = Location::none();
        let expr = checked_expression(PropertyClass::SafetyCheck);
        let var = Expr::symbol_expression("value", Type::bool());
        for stmt in [
            expr.clone().as_stmt(loc),
            Stmt::assign(var.clone(), expr.clone(), loc),
            Stmt::decl(var, Some(expr.clone()), loc),
            Stmt::ret(Some(expr.clone()), loc),
            Stmt::if_then_else(expr.clone(), Stmt::skip(loc), None, loc),
            expr.not().and(Expr::bool_true()).as_stmt(loc),
        ] {
            assert!(has_quantifier_safety_check(&stmt), "missed nested check: {stmt:?}");
        }
    }

    #[test]
    fn quantifier_scanner_covers_safety_property_classes() {
        for class in [
            PropertyClass::SafetyCheck,
            PropertyClass::ArithmeticOverflow,
            PropertyClass::ExactDiv,
            PropertyClass::FiniteCheck,
        ] {
            assert!(has_quantifier_safety_check(&Stmt::assert_false(
                class.as_str(),
                "test check",
                Location::none()
            )));
        }
    }

    #[test]
    fn quantifier_scanner_ignores_other_assertions() {
        for class in
            [PropertyClass::Assertion, PropertyClass::Cover, PropertyClass::ReachabilityCheck]
        {
            assert!(!has_quantifier_safety_check(
                &checked_expression(class).as_stmt(Location::none())
            ));
        }
    }

    #[test]
    fn nested_quantifiers_preserve_check_dependencies() {
        let loc = Location::none();
        let variable = Expr::symbol_expression("nested", Type::size_t());
        let mut checked_variables = HashSet::new();
        for expr in [
            Expr::forall_expr(Type::bool(), variable.clone(), Expr::bool_true()),
            Expr::exists_expr(Type::bool(), variable, Expr::bool_true()),
        ] {
            for (parent_has_checks, child_has_checks) in
                [(false, false), (true, false), (false, true)]
            {
                checked_variables.clear();
                if child_has_checks {
                    checked_variables.insert("nested".into());
                }
                assert_eq!(
                    scan_quantifier_statement(
                        &expr.clone().as_stmt(loc),
                        QuantifierScan::Nested {
                            checked_variables: &checked_variables,
                            parent_has_checks,
                        },
                    ),
                    parent_has_checks || child_has_checks,
                );
            }
        }
        let assertion = checked_expression(PropertyClass::Assertion).as_stmt(loc);
        assert!(scan_quantifier_statement(&assertion, QuantifierScan::MayDiscard));
        for class in [PropertyClass::ReachabilityCheck, PropertyClass::CodeCoverage] {
            assert!(!scan_quantifier_statement(
                &checked_expression(class).as_stmt(loc),
                QuantifierScan::MayDiscard,
            ));
        }
        assert!(!scan_quantifier_statement(
            &Expr::bool_true().as_stmt(loc),
            QuantifierScan::MayDiscard,
        ));
    }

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
        assert!(
            matches!(extracted.value(), ExprValue::If { .. }),
            "expected If, got {extracted:?}"
        );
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
