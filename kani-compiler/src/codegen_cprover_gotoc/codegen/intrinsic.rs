// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
//! this module handles intrinsics
use super::typ;
use super::{PropertyClass, bb_label};
use crate::codegen_cprover_gotoc::codegen::ty_stable::pointee_type_stable;
use crate::codegen_cprover_gotoc::{GotocCtx, utils};
use crate::intrinsics::Intrinsic;
use crate::unwrap_or_return_codegen_unimplemented_stmt;
use cbmc::goto_program::{
    ArithmeticOverflowResult, BinaryOperator, BuiltinFn, Expr, Location, Stmt, Type,
};
use rustc_middle::ty::TypingEnv;
use rustc_middle::ty::layout::ValidityRequirement;
use rustc_public::mir::mono::Instance;
use rustc_public::mir::{BasicBlockIdx, Operand, Place};
use rustc_public::rustc_internal;
use rustc_public::ty::{GenericArgs, RigidTy, Span, Ty, TyKind, UintTy};
use tracing::debug;

const VOLATILE_LOAD_UNINHABITED: &str =
    "volatile load of an uninhabited type has undefined behavior";

pub struct SizeAlign {
    pub size: Expr,
    pub align: Expr,
}

enum VTableInfo {
    Size,
    Align,
}

impl GotocCtx<'_, '_> {
    fn binop<F: FnOnce(Expr, Expr) -> Expr>(
        &mut self,
        place: &Place,
        mut fargs: Vec<Expr>,
        f: F,
        loc: Location,
    ) -> Stmt {
        let arg1 = fargs.remove(0);
        let arg2 = fargs.remove(0);
        let expr = f(arg1, arg2);
        self.codegen_expr_to_place_stable(place, expr, loc)
    }

    /// Given a call to an compiler intrinsic, generate the call and the `goto` terminator
    /// Note that in some cases, the intrinsic might never return (e.g. `panic`) in which case
    /// there is no terminator.
    pub fn codegen_funcall_of_intrinsic(
        &mut self,
        instance: Instance,
        args: &[Operand],
        destination: &Place,
        target: Option<BasicBlockIdx>,
        span: Span,
    ) -> Stmt {
        if let Some(target) = target {
            let loc = self.codegen_span_stable(span);
            let fargs = args.iter().map(|arg| self.codegen_operand_stable(arg)).collect::<Vec<_>>();
            Stmt::block(
                vec![
                    self.codegen_intrinsic(instance, fargs, destination, span),
                    Stmt::goto(bb_label(target), loc),
                ],
                loc,
            )
        } else {
            self.codegen_never_return_intrinsic(instance, span)
        }
    }

    /// Handles codegen for non returning intrinsics
    /// Non returning intrinsics are not associated with a destination
    pub fn codegen_never_return_intrinsic(&mut self, instance: Instance, span: Span) -> Stmt {
        let intrinsic = instance.intrinsic_name().unwrap();

        debug!("codegen_never_return_intrinsic:\n\tinstance {:?}\n\tspan {:?}", instance, span);

        match intrinsic.as_str() {
            // `abort` was renamed to `abort_immediate`; the current pinned toolchain
            // only emits the latter. The `"abort"` arm is kept so the match still
            // handles a toolchain that predates the rename.
            // Kani compiles code with `-C panic=abort`, so an abort is reported like a panic.
            "abort" | "abort_immediate" => self.codegen_fatal_error(
                PropertyClass::Panic,
                &format!("reached intrinsic::{intrinsic}"),
                span,
            ),
            // Transmuting to an uninhabited type is UB.
            "transmute" => self.codegen_fatal_error(
                PropertyClass::SafetyCheck,
                "transmuting to uninhabited type has undefined behavior",
                span,
            ),
            // Reject uninhabited ZST results even when MIR has no return target.
            "volatile_load" if self.returns_uninhabited_zst(instance) => self.codegen_fatal_error(
                PropertyClass::SafetyCheck,
                VOLATILE_LOAD_UNINHABITED,
                span,
            ),
            _ => self.codegen_fatal_error(
                PropertyClass::UnsupportedConstruct,
                &format!("Unsupported intrinsic {intrinsic}"),
                span,
            ),
        }
    }

    fn returns_uninhabited_zst(&self, instance: Instance) -> bool {
        let ret_ty = instance.ty().kind().fn_sig().unwrap().skip_binder().output();
        self.is_zst_stable(ret_ty) && self.layout_of_stable(ret_ty).is_uninhabited()
    }

    /// c.f. `rustc_codegen_llvm::intrinsic` `impl IntrinsicCallMethods<'tcx>
    /// for Builder<'a, 'll, 'tcx>` `fn codegen_intrinsic_call` c.f.
    /// <https://doc.rust-lang.org/std/intrinsics/index.html>
    ///
    /// ### A note on type checking
    ///
    /// The backend/codegen generally assumes that at this point arguments have
    /// been type checked and that the given intrinsic is safe to call with the
    /// provided arguments. However in rare cases the intrinsics type signature
    /// is too permissive or has to be liberal because the types are enforced by
    /// the specific code gen/backend. In such cases we handle the type checking
    /// here. The type constraints enforced here must be at least as strict as
    /// the assertions made in in the builder functions in
    /// [`Expr`].
    fn codegen_intrinsic(
        &mut self,
        instance: Instance,
        mut fargs: Vec<Expr>,
        place: &Place,
        span: Span,
    ) -> Stmt {
        let intrinsic_name = instance.intrinsic_name().unwrap();
        let intrinsic_str = intrinsic_name.as_str();
        let loc = self.codegen_span_stable(span);
        debug!(?instance, "codegen_intrinsic");
        debug!(?fargs, "codegen_intrinsic");
        debug!(?place, "codegen_intrinsic");
        debug!(?span, "codegen_intrinsic");
        let sig = instance.ty().kind().fn_sig().unwrap().skip_binder();
        let ret_ty = sig.output();
        let farg_types = sig.inputs();
        let cbmc_ret_ty = self.codegen_ty_stable(ret_ty);

        // Codegens a simple intrinsic: ie. one which maps directly to a matching goto construct
        // We need to use this macro form because of a known limitation in rust
        // `codegen_simple_intrinsic!(self.get_sqrt(), Type::float())` gives the error message:
        //   error[E0499]: cannot borrow `*self` as mutable more than once at a time
        //    --> src/librustc_codegen_llvm/gotoc/intrinsic.rs:76:63
        //    |
        // 76 |                 codegen_simple_intrinsic!(self.get_sqrt(), Type::double())
        //    |                 ---- ------------------------                 ^^^^ second mutable borrow occurs here
        //    |                 |    |
        //    |                 |    first borrow later used by call
        //    |                 first mutable borrow occurs here

        //  To solve this, we need to store the `self.get_sqrt()` into a temporary variable.
        //  Using the macro form allows us to keep the call as a oneliner, while still making rust happy.
        //  TODO: https://github.com/model-checking/kani/issues/5
        macro_rules! codegen_simple_intrinsic {
            ($f:ident) => {{
                let mm = self.symbol_table.machine_model();
                let casted_fargs =
                    Expr::cast_arguments_to_target_equivalent_function_parameter_types(
                        &BuiltinFn::$f.as_expr(),
                        fargs,
                        mm,
                    );
                let expr = BuiltinFn::$f.call(casted_fargs, loc);
                self.codegen_expr_to_place_stable(place, expr, loc)
            }};
        }

        // Intrinsics which encode a division operation with overflow check
        macro_rules! codegen_op_with_div_overflow_check {
            ($f:ident) => {{
                let a = fargs.remove(0);
                let b = fargs.remove(0);
                let div_does_not_overflow = self.div_does_not_overflow(a.clone(), b.clone());
                let div_overflow_check = self.codegen_assert_assume(
                    div_does_not_overflow,
                    PropertyClass::ArithmeticOverflow,
                    format!("attempt to compute {} which would overflow", intrinsic_str).as_str(),
                    loc,
                );
                let res = a.$f(b);
                let expr_place = self.codegen_expr_to_place_stable(place, res, loc);
                Stmt::block(vec![div_overflow_check, expr_place], loc)
            }};
        }

        // Intrinsics which encode a simple wrapping arithmetic operation
        macro_rules! codegen_wrapping_op {
            ($f:ident) => {{ codegen_intrinsic_binop!($f) }};
        }

        // Intrinsics which encode a simple binary operation
        macro_rules! codegen_intrinsic_binop {
            ($f:ident) => {{ self.binop(place, fargs, |a, b| a.$f(b), loc) }};
        }

        // Intrinsics which encode a simple binary operation which need a machine model
        macro_rules! codegen_intrinsic_binop_with_mm {
            ($f:ident) => {{
                let arg1 = fargs.remove(0);
                let arg2 = fargs.remove(0);
                let expr = arg1.$f(arg2, self.symbol_table.machine_model());
                self.codegen_expr_to_place_stable(place, expr, loc)
            }};
        }

        // Intrinsics which encode count intrinsics (ctlz, cttz)
        // The `allow_zero` flag determines if calling these builtins with 0 causes UB
        macro_rules! codegen_count_intrinsic {
            ($builtin: ident, $allow_zero: expr) => {{
                let arg = fargs.remove(0);
                self.codegen_expr_to_place_stable(place, arg.$builtin($allow_zero), loc)
            }};
        }

        // Most atomic intrinsics do:
        //   1. Perform an operation on a primary argument (e.g., addition)
        //   2. Return the previous value of the primary argument
        // The primary argument is always passed by reference. In a sequential
        // context, atomic orderings can be ignored.
        //
        // Atomic binops are transformed as follows:
        // -------------------------
        // var = atomic_op(var1, var2)
        // -------------------------
        // unsigned char tmp;
        // tmp = *var1;
        // *var1 = op(*var1, var2);
        // var = tmp;
        // -------------------------
        //
        // In fetch functions of atomic_ptr such as https://doc.rust-lang.org/std/sync/atomic/struct.AtomicPtr.html#method.fetch_byte_add,
        // the type of var1 is a pointer.
        // In this case, var2 is guaranteed to be a usize,
        // c.f. https://github.com/rust-lang/rust/blob/a1531335fe2807715fff569904d99602022643a7/library/core/src/intrinsics/mod.rs#L203
        // We transform such binops as follows to avoid typecheck failure.
        // -------------------------
        // var = atomic_op(var1, var2)
        // -------------------------
        // unsigned char tmp;
        // tmp = *var1;
        // *var1 = (typeof var1)op((size_t)*var1, var2);
        // var = tmp;
        // -------------------------
        //
        // Note: Atomic arithmetic operations wrap around on overflow.
        macro_rules! codegen_atomic_binop {
            ($op: ident) => {{
                let loc = self.codegen_span_stable(span);
                self.store_concurrent_construct(intrinsic_str, loc);
                let var1_ref = fargs.remove(0);
                let var1 = var1_ref.dereference();
                let (tmp, decl_stmt) =
                    self.decl_temp_variable(var1.typ().clone(), Some(var1.to_owned()), loc);
                let var2 = fargs.remove(0);
                let op_expr = if var1.typ().is_pointer() {
                    (var1.clone().cast_to(Type::c_size_t()))
                        .$op(var2)
                        .with_location(loc)
                        .cast_to(var1.typ().clone())
                } else {
                    (var1.clone()).$op(var2).with_location(loc)
                };
                let assign_stmt = (var1.clone()).assign(op_expr, loc);
                let res_stmt = self.codegen_expr_to_place_stable(place, tmp.clone(), loc);
                Stmt::atomic_block(vec![decl_stmt, assign_stmt, res_stmt], loc)
            }};
        }

        let intrinsic = Intrinsic::from_instance(&instance);

        // A SIMD intrinsic operates on SIMD vectors (see `Intrinsic::simd_vector_operand`). rustc's
        // codegen backends reject any other instantiation, but Kani replaces those backends, so a
        // scalar can reach this point (e.g. autoharness instantiating stdarch's `simd_imin::<T>`
        // with `T = i32`, or a harness calling such a helper directly). Report it as unsupported
        // rather than panic in the codegen below.
        if let Some(ty) = intrinsic.simd_vector_operand(farg_types, ret_ty)
            && !ty.kind().is_simd()
        {
            return self.codegen_unimplemented_stmt(
                &format!("`{intrinsic_str}` on non-SIMD type `{ty}`"),
                loc,
                "https://github.com/model-checking/kani/issues/new/choose",
            );
        }

        match intrinsic {
            Intrinsic::AddWithOverflow => {
                self.codegen_op_with_overflow(BinaryOperator::OverflowResultPlus, fargs, place, loc)
            }
            Intrinsic::AlignOf => {
                let genarg = instance.args();
                let tys = genarg.0.clone();
                let t = tys.first().unwrap().ty().unwrap();
                let layout = self.layout_of_stable(*t);
                let expr = Expr::int_constant(layout.align.bytes(), Type::size_t());
                self.codegen_expr_to_place_stable(place, expr, loc)
            }
            Intrinsic::ArithOffset => self.codegen_arith_offset(fargs, farg_types[0], place, loc),
            Intrinsic::AssertInhabited => {
                self.codegen_assert_intrinsic(instance, intrinsic_str, span)
            }
            Intrinsic::AssertMemUninitializedValid => {
                self.codegen_assert_intrinsic(instance, intrinsic_str, span)
            }
            Intrinsic::AssertZeroValid => {
                self.codegen_assert_intrinsic(instance, intrinsic_str, span)
            }
            // https://doc.rust-lang.org/core/intrinsics/fn.assume.html
            // Informs the optimizer that a condition is always true.
            // If the condition is false, the behavior is undefined.
            Intrinsic::Assume => self.codegen_assert_assume(
                fargs.remove(0).cast_to(Type::bool()),
                PropertyClass::Assume,
                "Rust intrinsic assumption failed",
                loc,
            ),
            Intrinsic::AtomicAnd => codegen_atomic_binop!(bitand),
            Intrinsic::AtomicCxchg | Intrinsic::AtomicCxchgWeak => {
                self.codegen_atomic_cxchg(intrinsic_str, fargs, place, loc)
            }

            Intrinsic::AtomicFence => self.codegen_atomic_noop(intrinsic_str, loc),
            Intrinsic::AtomicLoad => self.codegen_atomic_load(intrinsic_str, fargs, place, loc),
            Intrinsic::AtomicMax => codegen_atomic_binop!(max),
            Intrinsic::AtomicMin => codegen_atomic_binop!(min),
            Intrinsic::AtomicNand => codegen_atomic_binop!(bitnand),
            Intrinsic::AtomicOr => codegen_atomic_binop!(bitor),
            Intrinsic::AtomicSingleThreadFence => self.codegen_atomic_noop(intrinsic_str, loc),
            Intrinsic::AtomicStore => self.codegen_atomic_store(intrinsic_str, fargs, place, loc),
            Intrinsic::AtomicUmax => codegen_atomic_binop!(max),
            Intrinsic::AtomicUmin => codegen_atomic_binop!(min),
            Intrinsic::AtomicXadd => codegen_atomic_binop!(plus),
            Intrinsic::AtomicXchg => self.codegen_atomic_store(intrinsic_str, fargs, place, loc),
            Intrinsic::AtomicXor => codegen_atomic_binop!(bitxor),
            Intrinsic::AtomicXsub => codegen_atomic_binop!(sub),
            Intrinsic::Bitreverse => {
                self.codegen_expr_to_place_stable(place, fargs.remove(0).bitreverse(), loc)
            }
            // black_box is an identity function that hints to the compiler
            // to be maximally pessimistic to limit optimizations
            Intrinsic::BlackBox => self.codegen_expr_to_place_stable(place, fargs.remove(0), loc),
            Intrinsic::Breakpoint => Stmt::skip(loc),
            Intrinsic::Bswap => {
                self.codegen_expr_to_place_stable(place, fargs.remove(0).bswap(), loc)
            }
            Intrinsic::CeilF32 => codegen_simple_intrinsic!(Ceilf),
            Intrinsic::CeilF64 => codegen_simple_intrinsic!(Ceil),
            Intrinsic::CompareBytes => self.codegen_compare_bytes(fargs, place, loc),
            Intrinsic::Copy => {
                self.codegen_copy(intrinsic_str, false, fargs, farg_types, Some(place), loc)
            }
            Intrinsic::CopySignF32 => codegen_simple_intrinsic!(Copysignf),
            Intrinsic::CopySignF64 => codegen_simple_intrinsic!(Copysign),
            Intrinsic::CosF32 => codegen_simple_intrinsic!(Cosf),
            Intrinsic::CosF64 => codegen_simple_intrinsic!(Cos),
            Intrinsic::Ctlz => codegen_count_intrinsic!(ctlz, true),
            Intrinsic::CtlzNonZero => codegen_count_intrinsic!(ctlz, false),
            Intrinsic::Ctpop => self.codegen_ctpop(place, span, fargs.remove(0), farg_types[0]),
            Intrinsic::Cttz => codegen_count_intrinsic!(cttz, true),
            Intrinsic::CttzNonZero => codegen_count_intrinsic!(cttz, false),
            Intrinsic::DiscriminantValue => {
                let sig = instance.ty().kind().fn_sig().unwrap().skip_binder();
                let ty = pointee_type_stable(sig.inputs()[0]).unwrap();
                let e = self.codegen_get_discriminant(fargs.remove(0).dereference(), ty, ret_ty);
                self.codegen_expr_to_place_stable(place, e, loc)
            }
            Intrinsic::ExactDiv => self.codegen_exact_div(fargs, place, loc),
            Intrinsic::Exp2F32 => codegen_simple_intrinsic!(Exp2f),
            Intrinsic::Exp2F64 => codegen_simple_intrinsic!(Exp2),
            Intrinsic::ExpF32 => codegen_simple_intrinsic!(Expf),
            Intrinsic::ExpF64 => codegen_simple_intrinsic!(Exp),
            // CBMC models neither `fabsf16` nor `fabsf128`, so compute the absolute
            // value by clearing the IEEE sign bit. This is exactly `fabs` for every
            // input (NaN, +/-0, and +/-inf included).
            Intrinsic::FabsF16 => {
                let arg = fargs.remove(0);
                let bits = arg.transmute_to(Type::unsigned_int(16), &self.symbol_table);
                let abs_bits = bits.bitand(Expr::int_constant(0x7fff, Type::unsigned_int(16)));
                let result = abs_bits.transmute_to(Type::float16(), &self.symbol_table);
                self.codegen_expr_to_place_stable(place, result, loc)
            }
            Intrinsic::FabsF128 => {
                let arg = fargs.remove(0);
                let bits = arg.transmute_to(Type::unsigned_int(128), &self.symbol_table);
                // `i128::MAX` (== `u128::MAX >> 1`) clears only the sign bit (bit 127).
                let abs_bits = bits.bitand(Expr::int_constant(i128::MAX, Type::unsigned_int(128)));
                let result = abs_bits.transmute_to(Type::float128(), &self.symbol_table);
                self.codegen_expr_to_place_stable(place, result, loc)
            }
            Intrinsic::FabsF32 => codegen_simple_intrinsic!(Fabsf),
            Intrinsic::FabsF64 => codegen_simple_intrinsic!(Fabs),
            Intrinsic::FaddFast => {
                let fargs_clone = fargs.clone();
                let binop_stmt = codegen_intrinsic_binop!(plus);
                self.add_fast_math_finiteness_checks(
                    intrinsic_str,
                    fargs_clone,
                    place,
                    binop_stmt,
                    span,
                )
            }
            Intrinsic::FdivFast => {
                let fargs_clone = fargs.clone();
                let binop_stmt = codegen_intrinsic_binop!(div);
                self.add_fast_math_finiteness_checks(
                    intrinsic_str,
                    fargs_clone,
                    place,
                    binop_stmt,
                    span,
                )
            }
            Intrinsic::FloatToIntUnchecked => self.codegen_float_to_int_unchecked(
                intrinsic_str,
                fargs.remove(0),
                farg_types[0],
                place,
                ret_ty,
                loc,
            ),
            Intrinsic::FloorF32 => codegen_simple_intrinsic!(Floorf),
            Intrinsic::FloorF64 => codegen_simple_intrinsic!(Floor),
            Intrinsic::FmafF32 => codegen_simple_intrinsic!(Fmaf),
            Intrinsic::FmafF64 => codegen_simple_intrinsic!(Fma),
            Intrinsic::FmulFast => {
                let fargs_clone = fargs.clone();
                let binop_stmt = codegen_intrinsic_binop!(mul);
                self.add_fast_math_finiteness_checks(
                    intrinsic_str,
                    fargs_clone,
                    place,
                    binop_stmt,
                    span,
                )
            }
            Intrinsic::Forget => Stmt::skip(loc),
            Intrinsic::FsubFast => {
                let fargs_clone = fargs.clone();
                let binop_stmt = codegen_intrinsic_binop!(sub);
                self.add_fast_math_finiteness_checks(
                    intrinsic_str,
                    fargs_clone,
                    place,
                    binop_stmt,
                    span,
                )
            }
            Intrinsic::IsValStaticallyKnown => {
                // Returning false is sound according do this intrinsic's documentation:
                // https://doc.rust-lang.org/nightly/std/intrinsics/fn.is_val_statically_known.html
                self.codegen_expr_to_place_stable(place, Expr::c_false(), loc)
            }
            Intrinsic::Likely => self.codegen_expr_to_place_stable(place, fargs.remove(0), loc),
            Intrinsic::Log10F32 => codegen_simple_intrinsic!(Log10f),
            Intrinsic::Log10F64 => codegen_simple_intrinsic!(Log10),
            Intrinsic::Log2F32 => codegen_simple_intrinsic!(Log2f),
            Intrinsic::Log2F64 => codegen_simple_intrinsic!(Log2),
            Intrinsic::LogF32 => codegen_simple_intrinsic!(Logf),
            Intrinsic::LogF64 => codegen_simple_intrinsic!(Log),
            Intrinsic::MaxNumF32 => codegen_simple_intrinsic!(Fmaxf),
            Intrinsic::MaxNumF64 => codegen_simple_intrinsic!(Fmax),
            Intrinsic::MinNumF32 => codegen_simple_intrinsic!(Fminf),
            Intrinsic::MinNumF64 => codegen_simple_intrinsic!(Fmin),
            Intrinsic::MulWithOverflow => {
                self.codegen_op_with_overflow(BinaryOperator::OverflowResultMult, fargs, place, loc)
            }
            Intrinsic::PowF32 => codegen_simple_intrinsic!(Powf),
            Intrinsic::PowF64 => codegen_simple_intrinsic!(Pow),
            Intrinsic::PowIF32 => codegen_simple_intrinsic!(Powif),
            Intrinsic::PowIF64 => codegen_simple_intrinsic!(Powi),
            Intrinsic::PtrGuaranteedCmp => self.codegen_ptr_guaranteed_cmp(fargs, place, loc),
            Intrinsic::RawEq => self.codegen_intrinsic_raw_eq(instance, fargs, place, loc),
            Intrinsic::RetagBoxToRaw => self.codegen_retag_box_to_raw(fargs, place, loc),
            Intrinsic::RotateLeft => codegen_intrinsic_binop!(rol),
            Intrinsic::RotateRight => codegen_intrinsic_binop!(ror),
            Intrinsic::RoundF32 => codegen_simple_intrinsic!(Roundf),
            Intrinsic::RoundF64 => codegen_simple_intrinsic!(Round),
            Intrinsic::RoundTiesEvenF32 | Intrinsic::RoundTiesEvenF64 => {
                self.codegen_round_to_integral(cbmc::RoundingMode::ToNearest, fargs, place, loc)
            }
            Intrinsic::SaturatingAdd => codegen_intrinsic_binop_with_mm!(saturating_add),
            Intrinsic::SaturatingSub => codegen_intrinsic_binop_with_mm!(saturating_sub),
            Intrinsic::SinF32 => codegen_simple_intrinsic!(Sinf),
            Intrinsic::SinF64 => codegen_simple_intrinsic!(Sin),
            Intrinsic::SimdAdd => self.codegen_simd_op_with_overflow(
                Expr::plus,
                Expr::add_overflow_p,
                fargs,
                intrinsic_str,
                place,
                loc,
            ),
            Intrinsic::SimdAnd => codegen_intrinsic_binop!(bitand),
            // TODO: `simd_rem` doesn't check for overflow cases for floating point operands.
            // <https://github.com/model-checking/kani/pull/2645>
            Intrinsic::SimdDiv | Intrinsic::SimdRem => {
                self.codegen_simd_div_with_overflow(fargs, intrinsic_str, place, loc)
            }
            Intrinsic::SimdEq => self.codegen_simd_cmp(
                Expr::vector_eq,
                fargs,
                place,
                farg_types,
                ret_ty,
                intrinsic_str,
                loc,
            ),
            Intrinsic::SimdReduceAll => {
                // Boolean AND-reduction: returns whether every lane is "true". The
                // argument is a mask-like integer vector (lanes are 0 or all-ones),
                // so a lane is true iff it is non-zero.
                let vec = fargs.remove(0);
                let (size, _) = self.simd_size_and_type(farg_types[0]);
                let lane =
                    |v: &Expr, i: u64| v.clone().index_array(Expr::int_constant(i, Type::size_t()));
                let lane_true = |l: Expr| {
                    let zero = Expr::int_constant(0, l.typ().clone());
                    l.neq(zero)
                };
                let mut acc = lane_true(lane(&vec, 0));
                for i in 1..size {
                    acc = acc.and(lane_true(lane(&vec, i)));
                }
                self.codegen_expr_to_place_stable(place, acc.cast_to(cbmc_ret_ty), loc)
            }
            Intrinsic::SimdReduceMax => {
                self.codegen_simd_reduce_max_min(true, fargs, place, farg_types, intrinsic_str, loc)
            }
            Intrinsic::SimdReduceMin => self.codegen_simd_reduce_max_min(
                false,
                fargs,
                place,
                farg_types,
                intrinsic_str,
                loc,
            ),
            Intrinsic::SimdExtract => {
                self.codegen_intrinsic_simd_extract(fargs, place, farg_types, ret_ty, span)
            }
            Intrinsic::SimdGe => self.codegen_simd_cmp(
                Expr::vector_ge,
                fargs,
                place,
                farg_types,
                ret_ty,
                intrinsic_str,
                loc,
            ),
            Intrinsic::SimdGt => self.codegen_simd_cmp(
                Expr::vector_gt,
                fargs,
                place,
                farg_types,
                ret_ty,
                intrinsic_str,
                loc,
            ),
            Intrinsic::SimdInsert => {
                self.codegen_intrinsic_simd_insert(fargs, place, cbmc_ret_ty, farg_types, loc)
            }
            Intrinsic::SimdLe => self.codegen_simd_cmp(
                Expr::vector_le,
                fargs,
                place,
                farg_types,
                ret_ty,
                intrinsic_str,
                loc,
            ),
            Intrinsic::SimdLt => self.codegen_simd_cmp(
                Expr::vector_lt,
                fargs,
                place,
                farg_types,
                ret_ty,
                intrinsic_str,
                loc,
            ),
            Intrinsic::SimdMul => self.codegen_simd_op_with_overflow(
                Expr::mul,
                Expr::mul_overflow_p,
                fargs,
                intrinsic_str,
                place,
                loc,
            ),
            Intrinsic::SimdNe => self.codegen_simd_cmp(
                Expr::vector_neq,
                fargs,
                place,
                farg_types,
                ret_ty,
                intrinsic_str,
                loc,
            ),
            Intrinsic::SimdOr => codegen_intrinsic_binop!(bitor),
            Intrinsic::SimdShl | Intrinsic::SimdShr => {
                self.codegen_simd_shift_with_distance_check(fargs, intrinsic_str, place, loc)
            }
            Intrinsic::SimdShuffle(stripped) => {
                let Some(n) = self.simd_shuffle_length(stripped.as_str(), farg_types, span) else {
                    return self.codegen_unimplemented_stmt(
                        &format!(
                            "`{intrinsic_str}` with the index type `{}` (not a SIMD vector of `u32`)",
                            farg_types[2]
                        ),
                        loc,
                        "https://github.com/model-checking/kani/issues/new/choose",
                    );
                };
                self.codegen_intrinsic_simd_shuffle(fargs, place, farg_types, ret_ty, n, span)
            }
            Intrinsic::SimdSplat => {
                // Broadcast the scalar argument to every lane of the result vector.
                let val = fargs.remove(0);
                let (size, ret_base_type) = self.simd_size_and_type(ret_ty);
                // `simd_splat<T, U>(value: U) -> T` has independent generic parameters,
                // so a monomorphization where `U` is not `T`'s element type can reach
                // codegen. Report it as unsupported (like `simd_extract` and `simd_insert`
                // above) rather than silently casting the value. An error here would abort
                // the whole crate; as an unsupported construct it fails only the harnesses
                // that reach it.
                if farg_types[0] != ret_base_type {
                    return self.codegen_unimplemented_stmt(
                        &format!(
                            "`{intrinsic_str}` with the argument type `{}` (the output `{ret_ty}` has `{ret_base_type}` lanes)",
                            farg_types[0]
                        ),
                        loc,
                        "https://github.com/model-checking/kani/issues/new/choose",
                    );
                }
                let elem_ty = cbmc_ret_ty.base_type().unwrap().clone();
                let elems = vec![val.cast_to(elem_ty); size as usize];
                self.codegen_expr_to_place_stable(place, Expr::vector_expr(cbmc_ret_ty, elems), loc)
            }
            Intrinsic::SimdSub => self.codegen_simd_op_with_overflow(
                Expr::sub,
                Expr::sub_overflow_p,
                fargs,
                intrinsic_str,
                place,
                loc,
            ),
            Intrinsic::SimdXor => codegen_intrinsic_binop!(bitxor),
            Intrinsic::SizeOf => {
                let genarg = instance.args();
                let tys = genarg.0.clone();
                let t = tys.first().unwrap().ty().unwrap();
                let layout = self.layout_of_stable(*t);
                let expr = Expr::int_constant(layout.size.bytes_usize(), Type::size_t())
                    .with_size_of_annotation(self.codegen_ty_stable(*t));
                self.codegen_expr_to_place_stable(place, expr, loc)
            }
            Intrinsic::SqrtF32 => codegen_simple_intrinsic!(Sqrtf),
            Intrinsic::SqrtF64 => codegen_simple_intrinsic!(Sqrt),
            Intrinsic::SubWithOverflow => self.codegen_op_with_overflow(
                BinaryOperator::OverflowResultMinus,
                fargs,
                place,
                loc,
            ),
            Intrinsic::Transmute => self.codegen_intrinsic_transmute(fargs, ret_ty, place, loc),
            Intrinsic::TruncF32 => codegen_simple_intrinsic!(Truncf),
            Intrinsic::TruncF64 => codegen_simple_intrinsic!(Trunc),
            Intrinsic::TypedSwap => self.codegen_swap(fargs, farg_types, loc),
            // No alignment assertion for these two, by design: tolerating a
            // misaligned pointer is the entire purpose of the `unaligned_*`
            // variants. CBMC models the misaligned typed access byte-precisely,
            // so the plain dereference is faithful -- see the byte-wise oracle
            // tests in `tests/kani/Intrinsics/Volatile/unaligned.rs`, which
            // compare the loaded value against `u32::from_ne_bytes` at every
            // offset -- native order, so the oracle stays byte-precise without
            // assuming an endianness. Dereferenceability itself is still checked
            // by `--pointer-check`, as for the aligned variants.
            Intrinsic::UnalignedVolatileLoad => {
                self.codegen_expr_to_place_stable(place, fargs.remove(0).dereference(), loc)
            }
            Intrinsic::UnalignedVolatileStore => {
                assert!(self.place_ty_stable(place).kind().is_unit());
                let dst = fargs.remove(0);
                let src = fargs.remove(0);
                let dst_typ = farg_types[0];
                if self.is_zst_stable(pointee_type_stable(dst_typ).unwrap()) {
                    // Do not dereference (and assign) a ZST -- same guard as
                    // `codegen_volatile_store`. A ZST pointer may legally be
                    // dangling-but-aligned, so this path is reachable.
                    Stmt::skip(loc)
                } else {
                    dst.dereference().assign(src, loc)
                }
            }
            Intrinsic::UncheckedDiv => codegen_op_with_div_overflow_check!(div),
            Intrinsic::UncheckedRem => codegen_op_with_div_overflow_check!(rem),
            Intrinsic::Unlikely => self.codegen_expr_to_place_stable(place, fargs.remove(0), loc),
            // These two document their safety requirements as "consistent
            // with `copy`" / "consistent with `copy_nonoverlapping`", so
            // reusing `codegen_copy` checks the conditions their own docs
            // state. Volatility itself constrains the optimizer (the access
            // must not be elided or reordered), which Kani has no need to
            // model since it performs no such optimization.
            //
            // One direction is worth being explicit about: the volatile
            // family's docs additionally permit pointers *outside* any Rust
            // allocation (the MMIO carve-out on `ptr::read_volatile`), which
            // the non-volatile counterparts do not. Reusing `codegen_copy`
            // therefore checks *at least* the documented UB conditions and is
            // conservative rather than exact -- a legal MMIO access may be
            // rejected by `--pointer-check`. That is incompleteness, never a
            // missed UB, which is the safe direction for a verifier.
            //
            // Both intrinsics are declared as `(dst, src, count)`, but
            // `codegen_copy` expects `fargs`/`farg_types` ordered as
            // `[src, dst, ..]` (it does `fargs.remove(0)` for `src` followed
            // by `fargs.remove(0)` for `dst`). So we swap the first two
            // entries of `fargs`, and build a `farg_types` slice with the
            // first two entries swapped as well, before delegating.
            Intrinsic::VolatileCopyMemory => {
                fargs.swap(0, 1);
                let swapped_types = [farg_types[1], farg_types[0]];
                self.codegen_copy(intrinsic_str, false, fargs, &swapped_types, Some(place), loc)
            }
            Intrinsic::VolatileCopyNonOverlappingMemory => {
                fargs.swap(0, 1);
                let swapped_types = [farg_types[1], farg_types[0]];
                self.codegen_copy(intrinsic_str, true, fargs, &swapped_types, Some(place), loc)
            }
            Intrinsic::VolatileLoad => self.codegen_volatile_load(fargs, farg_types, place, loc),
            // `volatile_set_memory(dst, val, count)` has the same argument
            // order as `write_bytes(dst, val, count)` (no `dst`/`src` swap is
            // needed, unlike the two copy intrinsics above), and its docs
            // state its safety requirements as "consistent with
            // `write_bytes`", so `codegen_write_bytes` checks the conditions
            // its own docs state. The same conservative-direction caveat as
            // the copy intrinsics above applies to the MMIO carve-out.
            Intrinsic::VolatileSetMemory => {
                assert!(self.place_ty_stable(place).kind().is_unit());
                self.codegen_write_bytes(fargs, farg_types, loc)
            }
            Intrinsic::VolatileStore => {
                assert!(self.place_ty_stable(place).kind().is_unit());
                self.codegen_volatile_store(fargs, farg_types, loc)
            }
            Intrinsic::VtableSize => self.vtable_info(VTableInfo::Size, fargs, place, loc),
            Intrinsic::VtableAlign => self.vtable_info(VTableInfo::Align, fargs, place, loc),
            Intrinsic::WrappingAdd => codegen_wrapping_op!(plus),
            Intrinsic::WrappingMul => codegen_wrapping_op!(mul),
            Intrinsic::WrappingSub => codegen_wrapping_op!(sub),
            Intrinsic::WriteBytes => {
                assert!(self.place_ty_stable(place).kind().is_unit());
                self.codegen_write_bytes(fargs, farg_types, loc)
            }
            Intrinsic::AlignOfVal
            | Intrinsic::PtrOffsetFrom
            | Intrinsic::PtrOffsetFromUnsigned
            | Intrinsic::SizeOfVal => {
                unreachable!("Kani models the intrinsic `{}` before codegen", intrinsic_str)
            }
            // Unimplemented
            Intrinsic::Unimplemented { name, issue_link } => {
                self.codegen_unimplemented_stmt(&name, loc, &issue_link)
            }
        }
    }

    /// Perform type checking and code generation for the `ctpop` rust intrinsic.
    fn codegen_ctpop(
        &mut self,
        target_place: &Place,
        span: Span,
        arg: Expr,
        arg_rust_ty: Ty,
    ) -> Stmt {
        if !arg.typ().is_integer() {
            self.intrinsics_typecheck_fail(span, "ctpop", "integer type", arg_rust_ty)
        } else {
            let loc = self.codegen_span_stable(span);
            self.codegen_expr_to_place_stable(target_place, arg.popcount(), loc)
        }
    }

    /// Report that a delayed type check on an intrinsic failed.
    ///
    /// The idea is to blame one of the arguments on the failed type check and
    /// report the type that was found for that argument in `actual`. The
    /// `expected` type for that argument can be very permissive (e.g. "some
    /// integer type") and as a result it allows a permissive string as
    /// description.
    ///
    /// Calling this function will abort the compilation though that is not
    /// obvious by the type.
    fn intrinsics_typecheck_fail(&self, span: Span, name: &str, expected: &str, actual: Ty) -> ! {
        utils::span_err(
            self.tcx,
            span,
            format!(
                "Type check failed for intrinsic `{name}`: Expected {expected}, found {actual}"
            ),
        );
        self.tcx.dcx().abort_if_errors();
        unreachable!("Rustc should have aborted already")
    }

    // Fast math intrinsics for floating point operations like `fadd_fast`
    // require that both their inputs AND their result are finite:
    // https://doc.rust-lang.org/std/intrinsics/fn.fadd_fast.html
    // This function adds assertions to check that the arguments are finite
    // (precondition) and that the result is also finite (postcondition).
    // Producing a non-finite result (e.g., overflow to infinity) is UB.
    fn add_fast_math_finiteness_checks(
        &mut self,
        intrinsic: &str,
        mut fargs: Vec<Expr>,
        place: &Place,
        stmt: Stmt,
        span: Span,
    ) -> Stmt {
        let arg1 = fargs.remove(0);
        let arg2 = fargs.remove(0);
        let msg1 = format!("first argument for {intrinsic} is finite");
        let msg2 = format!("second argument for {intrinsic} is finite");
        let msg_result = format!("result of {intrinsic} is finite");
        let loc = self.codegen_span_stable(span);
        let finite_check1 = self.codegen_assert_assume(
            arg1.is_finite(),
            PropertyClass::FiniteCheck,
            msg1.as_str(),
            loc,
        );
        let finite_check2 = self.codegen_assert_assume(
            arg2.is_finite(),
            PropertyClass::FiniteCheck,
            msg2.as_str(),
            loc,
        );
        // Check that the result is also finite (it's UB if the result overflows
        // to infinity or produces NaN).
        let result_expr = unwrap_or_return_codegen_unimplemented_stmt!(
            self,
            self.codegen_place_stable(place, loc)
        )
        .goto_expr;
        let finite_check_result = self.codegen_assert_assume(
            result_expr.is_finite(),
            PropertyClass::FiniteCheck,
            msg_result.as_str(),
            loc,
        );
        Stmt::block(vec![finite_check1, finite_check2, stmt, finite_check_result], loc)
    }

    fn div_does_not_overflow(&self, a: Expr, b: Expr) -> Expr {
        let mm = self.symbol_table.machine_model();
        let atyp = a.typ();
        let btyp = b.typ();
        let dividend_is_int_min = if atyp.is_signed(mm) {
            a.clone().eq(atyp.min_int_expr(mm))
        } else {
            Expr::bool_false()
        };
        let divisor_is_minus_one =
            if btyp.is_signed(mm) { b.clone().eq(btyp.one().neg()) } else { Expr::bool_false() };
        dividend_is_int_min.and(divisor_is_minus_one).not()
    }

    // Builds a floatbv_round_to_integral expression with specified cbmc::RoundingMode.
    fn codegen_round_to_integral(
        &mut self,
        rounding_mode: cbmc::RoundingMode,
        mut fargs: Vec<Expr>,
        place: &Place,
        loc: Location,
    ) -> Stmt {
        let place_ty = self.place_ty_stable(place);
        let result_type = self.codegen_ty_stable(place_ty);
        let f = fargs.remove(0);
        assert!(fargs.is_empty());
        let rm = Expr::int_constant(rounding_mode, Type::c_int());
        let expr = Expr::floatbv_round_to_integral(f, rm, result_type);
        self.codegen_expr_to_place_stable(place, expr, loc)
    }

    /// Intrinsics of the form *_with_overflow
    fn codegen_op_with_overflow(
        &mut self,
        binop: BinaryOperator,
        mut fargs: Vec<Expr>,
        place: &Place,
        loc: Location,
    ) -> Stmt {
        let place_ty = self.place_ty_stable(place);
        let result_type = self.codegen_ty_stable(place_ty);
        let left = fargs.remove(0);
        let right = fargs.remove(0);
        let res = self.codegen_binop_with_overflow(binop, left, right, result_type.clone(), loc);
        self.codegen_expr_to_place_stable(
            place,
            Expr::statement_expression(vec![res.as_stmt(loc)], result_type, loc),
            loc,
        )
    }

    fn codegen_exact_div(&mut self, mut fargs: Vec<Expr>, p: &Place, loc: Location) -> Stmt {
        // Check for undefined behavior conditions defined in
        // https://doc.rust-lang.org/std/intrinsics/fn.exact_div.html
        let a = fargs.remove(0);
        let b = fargs.remove(0);
        let atyp = a.typ();
        let btyp = b.typ();
        let division_is_exact = a.clone().rem(b.clone()).eq(atyp.zero());
        let divisor_is_nonzero = b.clone().neq(btyp.zero());
        let division_does_not_overflow = self.div_does_not_overflow(a.clone(), b.clone());
        Stmt::block(
            vec![
                self.codegen_assert_assume(
                    division_is_exact,
                    PropertyClass::ExactDiv,
                    "exact_div arguments divide exactly",
                    loc,
                ),
                self.codegen_assert_assume(
                    divisor_is_nonzero,
                    PropertyClass::ExactDiv,
                    "exact_div divisor is nonzero",
                    loc,
                ),
                self.codegen_assert_assume(
                    division_does_not_overflow,
                    PropertyClass::ExactDiv,
                    "exact_div division does not overflow",
                    loc,
                ),
                self.codegen_expr_to_place_stable(p, a.div(b), loc),
            ],
            loc,
        )
    }

    /// Generates either a panic or no-op for `assert_*` intrinsics.
    /// These are intrinsics that statically compile to panics if the type
    /// layout is invalid so we get a message that mentions the offending type.
    ///
    /// <https://doc.rust-lang.org/std/intrinsics/fn.assert_inhabited.html>
    /// <https://doc.rust-lang.org/std/intrinsics/fn.assert_mem_uninitialized_valid.html>
    /// <https://doc.rust-lang.org/std/intrinsics/fn.assert_zero_valid.html>
    fn codegen_assert_intrinsic(
        &mut self,
        instance: Instance,
        intrinsic: &str,
        span: Span,
    ) -> Stmt {
        // Get the type `T` from the `assert_fn<T>` definition.
        let args = instance_args(&instance);
        let target_ty = args.0[0].expect_ty();
        let layout = self.layout_of_stable(*target_ty);
        // Note: We follow the pattern seen in `codegen_panic_intrinsic` from `rustc_codegen_ssa`
        // https://github.com/rust-lang/rust/blob/master/compiler/rustc_codegen_ssa/src/mir/block.rs

        // For all intrinsics we first check `is_uninhabited` to give a more
        // precise error message
        if layout.is_uninhabited() {
            return self.codegen_fatal_error(
                PropertyClass::SafetyCheck,
                &format!("attempted to instantiate uninhabited type `{}`", *target_ty),
                span,
            );
        }

        let typing_env_and_type = TypingEnv::fully_monomorphized()
            .as_query_input(rustc_internal::internal(self.tcx, target_ty));

        // Then we check if the type allows "raw" initialization for the cases
        // where memory is zero-initialized or entirely uninitialized
        if intrinsic == "assert_zero_valid"
            && !self
                .tcx
                .check_validity_requirement((ValidityRequirement::Zero, typing_env_and_type))
                .unwrap()
        {
            return self.codegen_fatal_error(
                PropertyClass::SafetyCheck,
                &format!("attempted to zero-initialize type `{}`, which is invalid", *target_ty),
                span,
            );
        }

        if intrinsic == "assert_mem_uninitialized_valid"
            && !self
                .tcx
                .check_validity_requirement((
                    ValidityRequirement::UninitMitigated0x01Fill,
                    typing_env_and_type,
                ))
                .unwrap()
        {
            return self.codegen_fatal_error(
                PropertyClass::SafetyCheck,
                &format!(
                    "attempted to leave type `{}` uninitialized, which is invalid",
                    *target_ty
                ),
                span,
            );
        }

        // Otherwise we generate a no-op statement
        let loc = self.codegen_span_stable(span);
        Stmt::skip(loc)
    }

    /// An atomic load simply returns the value referenced
    /// in its argument (as in other atomic operations)
    /// -------------------------
    /// var = atomic_load(var1)
    /// -------------------------
    /// var = *var1;
    /// -------------------------
    fn codegen_atomic_load(
        &mut self,
        intrinsic: &str,
        mut fargs: Vec<Expr>,
        p: &Place,
        loc: Location,
    ) -> Stmt {
        self.store_concurrent_construct(intrinsic, loc);
        let var1_ref = fargs.remove(0);
        let var1 = var1_ref.dereference().with_location(loc);
        let res_stmt = self.codegen_expr_to_place_stable(p, var1, loc);
        Stmt::atomic_block(vec![res_stmt], loc)
    }

    /// An atomic compare-and-exchange updates the value referenced in
    /// its primary argument and returns a tuple that contains:
    ///  * the previous value
    ///  * a boolean value indicating whether the operation was successful or not
    /// -------------------------
    /// var = atomic_cxchg(var1, var2, var3)
    /// -------------------------
    /// unsigned char tmp;
    /// bool success;
    /// tmp = *var1;
    /// success = (*var1 == var2);
    /// if (success) *var1 = var3;
    /// var = (tmp, success);
    /// -------------------------
    fn codegen_atomic_cxchg(
        &mut self,
        intrinsic: &str,
        mut fargs: Vec<Expr>,
        p: &Place,
        loc: Location,
    ) -> Stmt {
        self.store_concurrent_construct(intrinsic, loc);
        let var1_ref = fargs.remove(0);
        let var1 = var1_ref.dereference().with_location(loc);
        let (tmp, decl_stmt) =
            self.decl_temp_variable(var1.typ().clone(), Some(var1.to_owned()), loc);
        let var2 = fargs.remove(0).with_location(loc);
        let var3 = fargs.remove(0).with_location(loc);
        let eq_expr = var1.clone().eq(var2);
        // Store the comparison result so we can use it both for the condition and the return value
        let (success, success_decl) = self.decl_temp_variable(Type::bool(), Some(eq_expr), loc);
        let assign_stmt = var1.assign(var3, loc);
        let cond_update_stmt = Stmt::if_then_else(success.clone(), assign_stmt, None, loc);
        let place_type = self.place_ty_stable(p);
        let res_type = self.codegen_ty_stable(place_type);
        let tuple_expr = Expr::struct_expr_from_values(
            res_type,
            vec![tmp, success.cast_to(Type::c_bool())],
            &self.symbol_table,
        )
        .with_location(loc);
        let res_stmt = self.codegen_expr_to_place_stable(p, tuple_expr, loc);
        Stmt::atomic_block(vec![decl_stmt, success_decl, cond_update_stmt, res_stmt], loc)
    }

    /// Code generation shared by atomic stores and exchanges.
    /// A store writes the new value without reading the old one.
    /// An exchange also reads and returns the previous value.
    fn codegen_atomic_store(
        &mut self,
        intrinsic: &str,
        mut fargs: Vec<Expr>,
        place: &Place,
        loc: Location,
    ) -> Stmt {
        self.store_concurrent_construct(intrinsic, loc);
        let var1_ref = fargs.remove(0);
        let var1 = var1_ref.dereference().with_location(loc);
        let var2 = fargs.remove(0).with_location(loc);
        if self.place_ty_stable(place).kind().is_unit() {
            return Stmt::atomic_block(vec![var1.assign(var2, loc)], loc);
        }
        let (tmp, decl_stmt) =
            self.decl_temp_variable(var1.typ().clone(), Some(var1.to_owned()), loc);
        let assign_stmt = var1.assign(var2, loc);
        let res_stmt = self.codegen_expr_to_place_stable(place, tmp, loc);
        Stmt::atomic_block(vec![decl_stmt, assign_stmt, res_stmt], loc)
    }

    /// Atomic no-ops (e.g., atomic_fence) are transformed into SKIP statements
    fn codegen_atomic_noop(&mut self, intrinsic: &str, loc: Location) -> Stmt {
        self.store_concurrent_construct(intrinsic, loc);
        let skip_stmt = Stmt::skip(loc);
        Stmt::atomic_block(vec![skip_stmt], loc)
    }

    /// Copies `count * size_of::<T>()` bytes from `src` to `dst`.
    ///
    /// Note that this function handles code generation for:
    ///  1. The `copy` intrinsic.
    ///     <https://doc.rust-lang.org/core/intrinsics/fn.copy.html>
    ///  2. The `CopyNonOverlapping` statement.
    ///     <https://doc.rust-lang.org/core/intrinsics/fn.copy_nonoverlapping.html>
    ///
    /// Undefined behavior if any of these conditions are violated:
    ///  * Both `src`/`dst` must be properly aligned (done by alignment checks)
    ///  * Both `src`/`dst` must be valid for reads/writes of `count *
    ///      size_of::<T>()` bytes (done by calls to `memmove`)
    ///  * (Exclusive to nonoverlapping copy) The region of memory beginning
    ///    at `src` with a size of `count * size_of::<T>()` bytes must *not*
    ///    overlap with the region of memory beginning at `dst` with the same
    ///    size.
    ///
    /// In addition, we check that computing `count` in bytes (i.e., the third
    /// argument of the copy built-in call) would not overflow.
    pub fn codegen_copy(
        &mut self,
        intrinsic: &str,
        is_non_overlapping: bool,
        mut fargs: Vec<Expr>,
        farg_types: &[Ty],
        p: Option<&Place>,
        loc: Location,
    ) -> Stmt {
        // The two first arguments are pointers. It's safe to cast them to void
        // pointers or directly unwrap the `pointee_type` result as seen later.
        let src = fargs.remove(0).cast_to(Type::void_pointer());
        let dst = fargs.remove(0).cast_to(Type::void_pointer());

        // Generate alignment checks for both pointers
        let src_align = self.is_ptr_aligned(farg_types[0], src.clone());
        let src_align_check = self.codegen_assert_assume(
            src_align,
            PropertyClass::SafetyCheck,
            "`src` must be properly aligned",
            loc,
        );
        let dst_align = self.is_ptr_aligned(farg_types[1], dst.clone());
        let dst_align_check = self.codegen_assert_assume(
            dst_align,
            PropertyClass::SafetyCheck,
            "`dst` must be properly aligned",
            loc,
        );

        // Compute the number of bytes to be copied
        let count = fargs.remove(0);
        let pointee_type = pointee_type_stable(farg_types[0]).unwrap();
        let (count_bytes, overflow_check) =
            self.count_in_bytes(count, pointee_type, Type::size_t(), intrinsic, loc);

        // Build the call to the copy built-in (`memmove` or `memcpy`)
        let copy_builtin = if is_non_overlapping { BuiltinFn::Memcpy } else { BuiltinFn::Memmove };
        let copy_call = copy_builtin.call(vec![dst.clone(), src, count_bytes.clone()], loc);

        // The C implementations of `memmove` and `memcpy` do not allow an
        // invalid pointer for `src` nor `dst`, but the LLVM implementations
        // specify that a zero-length copy is a no-op:
        // https://llvm.org/docs/LangRef.html#llvm-memmove-intrinsic
        // https://llvm.org/docs/LangRef.html#llvm-memcpy-intrinsic
        // This comes up specifically when handling the empty string; CBMC will
        // fail on passing a reference to it unless we codegen this zero check.
        let copy_if_nontrivial = count_bytes.is_zero().ternary(dst, copy_call);
        let copy_expr = if let Some(p) = p {
            self.codegen_expr_to_place_stable(p, copy_if_nontrivial, loc)
        } else {
            copy_if_nontrivial.as_stmt(loc)
        };
        Stmt::block(vec![src_align_check, dst_align_check, overflow_check, copy_expr], loc)
    }

    /// This is an intrinsic that was added in
    /// <https://github.com/rust-lang/rust/pull/114382> that is essentially the
    /// same as memcmp: it compares two slices up to the specified length.
    /// The implementation is the same as the hook for `memcmp`.
    pub fn codegen_compare_bytes(
        &mut self,
        mut fargs: Vec<Expr>,
        place: &Place,
        loc: Location,
    ) -> Stmt {
        let lhs = fargs.remove(0).cast_to(Type::void_pointer());
        let rhs = fargs.remove(0).cast_to(Type::void_pointer());
        let len = fargs.remove(0);
        let (len_var, len_decl) = self.decl_temp_variable(len.typ().clone(), Some(len), loc);
        let (lhs_var, lhs_decl) = self.decl_temp_variable(lhs.typ().clone(), Some(lhs), loc);
        let (rhs_var, rhs_decl) = self.decl_temp_variable(rhs.typ().clone(), Some(rhs), loc);
        let is_len_zero = len_var.clone().is_zero();
        // We have to ensure that the pointers are valid even if we're comparing zero bytes.
        // According to Rust's current definition (see https://github.com/model-checking/kani/issues/1489),
        // this means they have to be non-null and aligned.
        // But alignment is automatically satisfied because `memcmp` takes `*const u8` pointers.
        let is_lhs_ok = lhs_var.clone().is_nonnull();
        let is_rhs_ok = rhs_var.clone().is_nonnull();
        let should_skip_pointer_checks = is_len_zero.and(is_lhs_ok).and(is_rhs_ok);
        let place_expr = unwrap_or_return_codegen_unimplemented_stmt!(
            self,
            self.codegen_place_stable(place, loc)
        )
        .goto_expr;
        let res = should_skip_pointer_checks.ternary(
            Expr::int_constant(0, place_expr.typ().clone()), // zero bytes are always equal (as long as pointers are nonnull and aligned)
            BuiltinFn::Memcmp
                .call(vec![lhs_var, rhs_var, len_var], loc)
                .cast_to(place_expr.typ().clone()),
        );
        let code = place_expr.assign(res, loc).with_location(loc);
        Stmt::block(vec![len_decl, lhs_decl, rhs_decl, code], loc)
    }

    // In some contexts (e.g., compilation-time evaluation),
    // `ptr_guaranteed_cmp` compares two pointers and returns:
    //  * 2 if the result is unknown.
    //  * 1 if they are guaranteed to be equal.
    //  * 0 if they are guaranteed to be not equal.
    // But at runtime, this intrinsic behaves as a regular pointer comparison.
    // Therefore, we return 1 if the pointers are equal and 0 otherwise.
    //
    // This intrinsic replaces `ptr_guaranteed_eq` and `ptr_guaranteed_ne`:
    // https://doc.rust-lang.org/beta/std/primitive.pointer.html#method.guaranteed_eq
    fn codegen_ptr_guaranteed_cmp(
        &mut self,
        mut fargs: Vec<Expr>,
        p: &Place,
        loc: Location,
    ) -> Stmt {
        let a = fargs.remove(0);
        let b = fargs.remove(0);
        let place_type = self.place_ty_stable(p);
        let res_type = self.codegen_ty_stable(place_type);
        let eq_expr = a.eq(b);
        let cmp_expr = eq_expr.ternary(res_type.one(), res_type.zero());
        self.codegen_expr_to_place_stable(p, cmp_expr, loc)
    }

    /// Computes the offset from a pointer.
    ///
    /// This function handles code generation for the `arith_offset` intrinsic.
    ///     <https://doc.rust-lang.org/std/intrinsics/fn.arith_offset.html>
    /// According to the documentation, the operation is always safe.
    fn codegen_arith_offset(
        &mut self,
        mut fargs: Vec<Expr>,
        pointer_type: Ty,
        p: &Place,
        loc: Location,
    ) -> Stmt {
        let src_ptr = fargs.remove(0);
        let offset = fargs.remove(0);

        if self.is_zst_stable(pointee_type_stable(pointer_type).unwrap()) {
            // CBMC's SMT2 pointer addition treats zero-sized pointees as one-byte elements.
            // Rust's arith_offset on a ZST has zero byte displacement (count * 0).

            // Evaluate both MIR operands in order. Emitting the offset as a
            // statement preserves safety checks on projected reads.
            let (base, base_decl) =
                self.decl_temp_variable(src_ptr.typ().clone(), Some(src_ptr), loc);
            let assign = self.codegen_expr_to_place_stable(p, base, loc);
            Stmt::block(vec![base_decl, offset.as_stmt(loc), assign], loc)
        } else {
            self.codegen_expr_to_place_stable(p, src_ptr.plus(offset), loc)
        }
    }

    /// A transmute is a bitcast from the argument type to the return type.
    /// <https://doc.rust-lang.org/std/intrinsics/fn.transmute.html>
    ///
    /// let bitpattern = unsafe {
    ///     std::mem::transmute::<f32, u32>(1.0)
    /// };
    /// assert!(bitpattern == 0x3F800000);
    ///
    /// Note that this cannot be handled using a simple cast: (uint32_t)(1.0) == 1, not 0x3F800000.
    /// We handle this using the coerce_to(t) operation, which translates to `*(t*)&`.
    /// The other options to handle this type corecion would be using type punning in a union, or a memcpy.
    /// The generated code is the moral equivalent of the following C:
    ///
    /// void main(void)
    /// {
    ///     unsigned int bitpattern;
    ///     float temp_0=1.0f;
    ///     bitpattern = *((unsigned int *)&temp_0);
    ///     assert(bitpattern == 0x3F800000);
    /// }
    ///
    /// Note(std): An earlier attempt to add alignment checks for both the argument and result types
    /// had catastrophic results in the regression. Hence, we don't perform any additional checks
    /// and only encode the transmute operation here.
    fn codegen_intrinsic_transmute(
        &mut self,
        mut fargs: Vec<Expr>,
        ret_ty: Ty,
        p: &Place,
        loc: Location,
    ) -> Stmt {
        assert!(fargs.len() == 1, "transmute had unexpected arguments {fargs:?}");
        let arg = fargs.remove(0);
        let cbmc_ret_ty = self.codegen_ty_stable(ret_ty);
        let expr = arg.transmute_to(cbmc_ret_ty, &self.symbol_table);
        self.codegen_expr_to_place_stable(p, expr, loc)
    }

    // `raw_eq` determines whether the raw bytes of two values are equal.
    // https://doc.rust-lang.org/core/intrinsics/fn.raw_eq.html
    //
    // The implementation below calls `memcmp` and returns equal if the result is zero, and
    // immediately returns zero when ZSTs are compared to mimic what compare_bytes and our memcmp
    // hook do.
    //
    // TODO: It's UB to call `raw_eq` if any of the bytes in the first or second
    // arguments are uninitialized. At present, we cannot detect if there is
    // uninitialized memory, but `raw_eq` would basically return a nondet. value
    // when one of the arguments is uninitialized.
    // https://github.com/model-checking/kani/issues/920
    fn codegen_intrinsic_raw_eq(
        &mut self,
        instance: Instance,
        mut fargs: Vec<Expr>,
        p: &Place,
        loc: Location,
    ) -> Stmt {
        let args = instance_args(&instance);
        let ty = *args.0[0].expect_ty();
        let dst = fargs.remove(0).cast_to(Type::void_pointer());
        let val = fargs.remove(0).cast_to(Type::void_pointer());
        let layout = self.layout_of_stable(ty);
        if layout.size.bytes() == 0 {
            self.codegen_expr_to_place_stable(p, Expr::int_constant(1, Type::c_bool()), loc)
        } else {
            let sz = Expr::int_constant(layout.size.bytes(), Type::size_t())
                .with_size_of_annotation(self.codegen_ty_stable(ty));
            let e = BuiltinFn::Memcmp
                .call(vec![dst, val, sz], loc)
                .eq(Type::c_int().zero())
                .cast_to(Type::c_bool());
            self.codegen_expr_to_place_stable(p, e, loc)
        }
    }

    // This is an operation that is primarily relevant for stacked borrow
    // checks.  For Kani, we simply return the pointer.
    fn codegen_retag_box_to_raw(&mut self, mut fargs: Vec<Expr>, p: &Place, loc: Location) -> Stmt {
        assert_eq!(fargs.len(), 1, "raw_box_to_box expected one argument");
        let arg = fargs.remove(0);
        self.codegen_expr_to_place_stable(p, arg, loc)
    }

    fn vtable_info(
        &mut self,
        info: VTableInfo,
        mut fargs: Vec<Expr>,
        place: &Place,
        loc: Location,
    ) -> Stmt {
        assert_eq!(fargs.len(), 1, "vtable intrinsics expects one raw pointer argument");
        let vtable_obj = fargs
            .pop()
            .unwrap()
            .cast_to(self.codegen_ty_common_vtable().to_pointer())
            .dereference();
        let expr = match info {
            VTableInfo::Size => vtable_obj.member(typ::VTABLE_SIZE_FIELD, &self.symbol_table),
            VTableInfo::Align => vtable_obj.member(typ::VTABLE_ALIGN_FIELD, &self.symbol_table),
        };
        self.codegen_expr_to_place_stable(place, expr, loc)
    }

    /// Gets the length for a `simd_shuffle*` instance, which comes in two
    /// forms:
    ///  1. `simd_shuffleN`, where `N` is a number which is part of the name
    ///     (e.g., `simd_shuffle4`).
    ///  2. `simd_shuffle`, where `N` isn't specified and must be computed from
    ///     the length of the indexes SIMD vector (the third argument).
    ///
    /// Returns `None` if the indexes of a `simd_shuffle` are not a SIMD vector of `u32`.
    fn simd_shuffle_length(
        &mut self,
        stripped: &str,
        farg_types: &[Ty],
        span: Span,
    ) -> Option<u64> {
        let n = if stripped.is_empty() {
            // Make sure that this is an SIMD vector, since only the
            // length-suffixed version of `simd_shuffle` (e.g.,
            // `simd_shuffle4`) is type-checked
            if farg_types[2].kind().is_simd()
                && matches!(
                    self.simd_size_and_type(farg_types[2]).1.kind(),
                    TyKind::RigidTy(RigidTy::Uint(UintTy::U32))
                )
            {
                self.simd_size_and_type(farg_types[2]).0
            } else {
                return None;
            }
        } else {
            stripped.parse().unwrap_or_else(|_| {
                utils::span_err(
                    self.tcx,
                    span,
                    "bad `simd_shuffle` instruction only caught in codegen?".to_string(),
                );
                // Return a dummy value
                u64::MIN
            })
        };
        self.tcx.dcx().abort_if_errors();
        Some(n)
    }

    /// This function computes the size and alignment of a dynamically-sized type.
    /// The implementations follows closely the SSA implementation found in
    /// `rustc_codegen_ssa::glue::size_and_align_of_dst`.
    pub fn size_and_align_of_dst(&mut self, ty: Ty, arg: Expr) -> SizeAlign {
        let layout = self.layout_of_stable(ty);
        let usizet = Type::size_t();
        if !layout.is_unsized() {
            let size = Expr::int_constant(layout.size.bytes_usize(), Type::size_t())
                .with_size_of_annotation(self.codegen_ty_stable(ty));
            let align = Expr::int_constant(layout.align.bytes(), usizet);
            return SizeAlign { size, align };
        }
        match ty.kind() {
            TyKind::RigidTy(RigidTy::Dynamic(..)) => {
                // For traits, we need to retrieve the size and alignment from the vtable.
                let vtable = arg.member("vtable", &self.symbol_table).dereference();
                SizeAlign {
                    size: vtable.clone().member("size", &self.symbol_table),
                    align: vtable.member("align", &self.symbol_table),
                }
            }
            TyKind::RigidTy(RigidTy::Foreign(_)) => {
                // An `extern type` has no known size; rustc lays it out with size 0 and align 1,
                // so only the fields before it count, as in rustc's own `dereferenceable` bounds.
                SizeAlign {
                    size: Type::size_t().zero(),
                    align: Expr::int_constant(layout.align.bytes(), usizet),
                }
            }
            TyKind::RigidTy(RigidTy::Slice(_)) | TyKind::RigidTy(RigidTy::Str) => {
                let unit_t = match ty.kind() {
                    TyKind::RigidTy(RigidTy::Slice(et)) => et,
                    TyKind::RigidTy(RigidTy::Str) => Ty::unsigned_ty(UintTy::U8),
                    _ => unreachable!(),
                };
                let unit = self.layout_of_stable(unit_t);
                // The info in this case is the length of the str, so the size is that
                // times the unit size.
                let size = Expr::int_constant(unit.size.bytes_usize(), Type::size_t())
                    .with_size_of_annotation(self.codegen_ty_stable(unit_t))
                    .mul(arg.member("len", &self.symbol_table));
                let align = Expr::int_constant(layout.align.bytes(), usizet);
                SizeAlign { size, align }
            }
            _ => {
                // This arm handles the case where the dynamically-sized type is nested within the type.
                // The first arm handled the case of the dynamically-sized type itself (a trait object).
                // This case assumes that layout correctly describes the layout of the type instance.
                // In particular, if this is an object of an enum type, the layout describes the
                // layout of the current variant.  The layout includes the offset from
                // the start of the object to the start of each field of the object.
                // The only size left in question is the size of the final field.

                // FIXME: Modify the macro calling this function to ensure that it is only called
                // with a dynamically-sized type (and not, for example, a pointer type of known size).

                assert!(!ty.kind().is_simd());

                // The offset of the nth field gives the size of the first n-1 fields.
                // FIXME: We assume they are aligned according to the machine-preferred alignment given by layout abi.
                let n = layout.fields.count() - 1;
                let sized_size =
                    Expr::int_constant(layout.fields.offset(n).bytes(), Type::size_t())
                        .with_size_of_annotation(self.codegen_ty_stable(ty));
                let sized_align = Expr::int_constant(layout.align.bytes(), Type::size_t());

                // Call this function recursively to compute the size and align for the last field.
                let field_ty = rustc_internal::stable(layout.field(self, n).ty);
                let SizeAlign { size: unsized_size, align: mut unsized_align } =
                    self.size_and_align_of_dst(field_ty, arg);

                // The size of the object is the sum of the sized and unsized portions.
                // FIXME: We should add padding between the sized and unsized portions,
                // but see the comment in ssa codegen saying this is not currently done
                // until issues #26403 and #27023 are resolved.
                let size = sized_size.plus(unsized_size);

                // Packed types ignore the alignment of their fields.
                if let TyKind::RigidTy(RigidTy::Adt(def, _)) = ty.kind()
                    && rustc_internal::internal(self.tcx, def).repr().packed()
                {
                    unsized_align = sized_align.clone();
                }

                // The alignment should be the maximum of the alignments for the
                // sized and unsized portions.
                let align = sized_align
                    .clone()
                    .ge(unsized_align.clone())
                    .ternary(sized_align, unsized_align);

                // Pad the size of the type to make it a multiple of align.
                // We follow the SSA implementation using bit arithmetic: (size + (align-1)) & -align
                // This assumes that align is a power of two, and that all values have the same size_t.

                let one = Expr::int_constant::<isize>(1, Type::size_t());
                let addend = align.clone().sub(one);
                let add = size.plus(addend);
                let neg = align.clone().neg();
                let size = add.bitand(neg);

                SizeAlign { size, align }
            }
        }
    }

    /// The size and alignment of the value of type `ty` that the pointer `arg` points to, as in
    /// `size_and_align_of_dst`, for a check that `arg` can be dereferenced, and for an unsized `ty`
    /// the condition under which that size is valid (a sized type's size always is). The size is
    /// computed without wrapping around: it is valid only if no step overflows and it is at most
    /// `isize::MAX`, as rustc requires of the metadata of a pointer to a valid value. So a
    /// `&[u16]` whose length is `1 << 63` gets no valid size, where `size_and_align_of_dst` gives
    /// it the size 0.
    ///
    /// The size of a sized type, and that of the elements of a slice, is the size of Kani's model
    /// of the type where that is smaller than rustc's layout: Kani models a `#[repr(simd)]` vector
    /// with its lanes only (`codegen_vector`), while rustc rounds its size up, for example to 16
    /// bytes for 10 `u8` lanes. An object of that type then has only the modeled bytes, and a
    /// read through `arg` accesses only those too.
    pub fn checked_size_and_align_of_dst(
        &mut self,
        ty: Ty,
        arg: Expr,
    ) -> (SizeAlign, Option<Expr>) {
        let layout = self.layout_of_stable(ty);
        let usizet = Type::size_t();
        let pointer_width = self.symbol_table.machine_model().pointer_width;
        let isize_max = Expr::int_constant((1u128 << (pointer_width - 1)) - 1, usizet.clone());
        if !layout.is_unsized() {
            let size = Expr::int_constant(self.model_size_of(ty), usizet.clone());
            let align = Expr::int_constant(layout.align.bytes(), usizet);
            return (SizeAlign { size, align }, None);
        }
        match ty.kind() {
            TyKind::RigidTy(RigidTy::Dynamic(..)) | TyKind::RigidTy(RigidTy::Foreign(_)) => {
                let size_align = self.size_and_align_of_dst(ty, arg);
                let fits = size_align.size.clone().le(isize_max);
                (size_align, Some(fits))
            }
            TyKind::RigidTy(RigidTy::Slice(_)) | TyKind::RigidTy(RigidTy::Str) => {
                let unit_t = match ty.kind() {
                    TyKind::RigidTy(RigidTy::Slice(et)) => et,
                    TyKind::RigidTy(RigidTy::Str) => Ty::unsigned_ty(UintTy::U8),
                    _ => unreachable!(),
                };
                let unit_size = Expr::int_constant(self.model_size_of(unit_t), usizet.clone());
                let ArithmeticOverflowResult { result: size, overflowed } =
                    unit_size.mul_overflow(arg.member("len", &self.symbol_table));
                let fits = overflowed.not().and(size.clone().le(isize_max));
                let align = Expr::int_constant(layout.align.bytes(), usizet);
                (SizeAlign { size, align }, Some(fits))
            }
            _ => {
                // A type whose last field is unsized, as in `size_and_align_of_dst`.
                let n = layout.fields.count() - 1;
                let sized_size =
                    Expr::int_constant(layout.fields.offset(n).bytes(), usizet.clone());
                let sized_align = Expr::int_constant(layout.align.bytes(), usizet.clone());
                let field_ty = rustc_internal::stable(layout.field(self, n).ty);
                let (SizeAlign { size: unsized_size, align: mut unsized_align }, unsized_fits) =
                    self.checked_size_and_align_of_dst(field_ty, arg);
                if let TyKind::RigidTy(RigidTy::Adt(def, _)) = ty.kind()
                    && rustc_internal::internal(self.tcx, def).repr().packed()
                {
                    unsized_align = sized_align.clone();
                }
                let align = sized_align
                    .clone()
                    .ge(unsized_align.clone())
                    .ternary(sized_align, unsized_align);
                // Round the size up to a multiple of the alignment, which is a power of two.
                let unpadded = sized_size.add_overflow(unsized_size);
                let one = Expr::int_constant(1, usizet);
                let padded = unpadded.result.add_overflow(align.clone().sub(one));
                let size = padded.result.bitand(align.clone().neg());
                let fits = unpadded
                    .overflowed
                    .not()
                    .and(padded.overflowed.not())
                    .and(size.clone().le(isize_max));
                let fits = match unsized_fits {
                    Some(unsized_fits) => unsized_fits.and(fits),
                    None => fits,
                };
                (SizeAlign { size, align }, Some(fits))
            }
        }
    }

    /// The number of bytes of a value of the sized type `ty` in Kani's model: rustc's size, or the
    /// size of the goto type where that is smaller (see `checked_size_and_align_of_dst`).
    fn model_size_of(&mut self, ty: Ty) -> u64 {
        let size = self.layout_of_stable(ty).size.bytes();
        let model_size = self.codegen_ty_stable(ty).sizeof(&self.symbol_table);
        size.min(model_size)
    }

    /// `simd_extract(vector, n)` returns the `n`-th element of `vector`
    ///
    /// We check that both the vector's base type and the return type are the
    /// same. In the case of some SIMD intrinsics, the backend is responsible
    /// for performing this and similar checks, and erroring out if it proceeds.
    fn codegen_intrinsic_simd_extract(
        &mut self,
        mut fargs: Vec<Expr>,
        p: &Place,
        rust_arg_types: &[Ty],
        rust_ret_type: Ty,
        span: Span,
    ) -> Stmt {
        assert!(fargs.len() == 2, "`simd_extract` had unexpected arguments {fargs:?}");
        let vec = fargs.remove(0);
        let index = fargs.remove(0);

        let loc = self.codegen_span_stable(span);
        let (_, vector_base_type) = self.simd_size_and_type(rust_arg_types[0]);
        if rust_ret_type != vector_base_type {
            return self.codegen_unimplemented_stmt(
                &format!(
                    "`simd_extract` with the result type `{rust_ret_type}` (the input `{}` has `{vector_base_type}` lanes)",
                    rust_arg_types[0]
                ),
                loc,
                "https://github.com/model-checking/kani/issues/new/choose",
            );
        }

        // A pointer lane is modeled as an integer of the same width (see `codegen_vector`), so the
        // extracted lane has to be cast back to the return type. `simd_insert` and `simd_splat`
        // cast in the other direction for the same reason. This is a no-op for every other element
        // type, where the lane type already is the return type.
        let ret_typ = self.codegen_ty_stable(rust_ret_type);
        self.codegen_expr_to_place_stable(p, vec.index_array(index).cast_to(ret_typ), loc)
    }

    /// Insert is a generic update of a single value in a SIMD vector.
    /// `P = simd_insert(vector, index, newval)` is here translated to
    /// `{ T v = vector; v[index] = (cast)newval; P = v; }`
    ///
    /// CBMC does not currently seem to implement intrinsics like insert e.g.:
    /// `**** WARNING: no body for function __builtin_ia32_vec_set_v4si`
    ///
    /// We check that both the vector's base type and the new value's type are
    /// the same. In the case of some SIMD intrinsics, the backend is
    /// responsible for performing this and similar checks, and erroring out if
    /// it proceeds.
    fn codegen_intrinsic_simd_insert(
        &mut self,
        mut fargs: Vec<Expr>,
        p: &Place,
        cbmc_ret_ty: Type,
        rust_arg_types: &[Ty],
        loc: Location,
    ) -> Stmt {
        assert!(fargs.len() == 3, "`simd_insert` had unexpected arguments {fargs:?}");
        let vec = fargs.remove(0);
        let index = fargs.remove(0);
        let newval = fargs.remove(0);

        let (_, vector_base_type) = self.simd_size_and_type(rust_arg_types[0]);
        if vector_base_type != rust_arg_types[2] {
            return self.codegen_unimplemented_stmt(
                &format!(
                    "`simd_insert` with the inserted type `{}` (the input `{}` has `{vector_base_type}` lanes)",
                    rust_arg_types[2], rust_arg_types[0],
                ),
                loc,
                "https://github.com/model-checking/kani/issues/new/choose",
            );
        }

        // Type checker should have ensured it's a vector type
        let elem_ty = cbmc_ret_ty.base_type().unwrap().clone();
        let (tmp, decl) = self.decl_temp_variable(cbmc_ret_ty, Some(vec), loc);
        Stmt::block(
            vec![
                decl,
                tmp.clone().index_array(index).assign(newval.cast_to(elem_ty), loc),
                self.codegen_expr_to_place_stable(p, tmp, loc),
            ],
            loc,
        )
    }

    /// `simd_reduce_max` (`is_max`) or `simd_reduce_min`. Both take integer vectors only (portable
    /// SIMD's float `reduce_max`/`reduce_min` fold with `max`/`min` instead), so any other lane type
    /// is reported as unsupported.
    fn codegen_simd_reduce_max_min(
        &mut self,
        is_max: bool,
        mut fargs: Vec<Expr>,
        place: &Place,
        farg_types: &[Ty],
        intrinsic_str: &str,
        loc: Location,
    ) -> Stmt {
        let (size, lane_ty) = self.simd_size_and_type(farg_types[0]);
        if !lane_ty.kind().is_integral() {
            return self.codegen_unimplemented_stmt(
                &format!("`{intrinsic_str}` on non-integer lane type `{lane_ty}`"),
                loc,
                "https://github.com/model-checking/kani/issues/new/choose",
            );
        }
        // rustc rejects any other result type with `E0511`; see `codegen_simd_cmp` for why the
        // check is ours and why it is an unsupported construct.
        let ret_ty = self.place_ty_stable(place);
        if ret_ty != lane_ty {
            return self.codegen_unimplemented_stmt(
                &format!(
                    "`{intrinsic_str}` with the result type `{ret_ty}` (lane type `{lane_ty}`)"
                ),
                loc,
                "https://github.com/model-checking/kani/issues/new/choose",
            );
        }
        let arg = fargs.remove(0);
        let (simd, simd_decl) = self.decl_temp_variable(arg.typ().clone(), Some(arg), loc);
        let lane = |i: u64| simd.clone().index_array(Expr::int_constant(i, Type::size_t()));
        // Folding into a variable keeps the expression linear in the number of lanes.
        let (acc, acc_decl) = self.decl_temp_variable(lane(0).typ().clone(), Some(lane(0)), loc);
        let mut stmts = vec![simd_decl, acc_decl];
        for i in 1..size {
            let keep = if is_max { acc.clone().ge(lane(i)) } else { acc.clone().le(lane(i)) };
            stmts.push(acc.clone().assign(keep.ternary(acc.clone(), lane(i)), loc));
        }
        let ret_typ = self.codegen_ty_stable(ret_ty);
        stmts.push(self.codegen_expr_to_place_stable(place, acc.cast_to(ret_typ), loc));
        Stmt::block(stmts, loc)
    }

    /// Generates code for a SIMD vector comparison intrinsic, after checking that the result type
    /// is a valid mask for the operands (see [crate::intrinsics::simd_mask_problem]). The argument
    /// types have already been checked to have the same length, so comparing the result against
    /// the first one is enough.
    #[allow(clippy::too_many_arguments)]
    fn codegen_simd_cmp<F: FnOnce(Expr, Expr, Type) -> Expr>(
        &mut self,
        f: F,
        mut fargs: Vec<Expr>,
        p: &Place,
        rust_arg_types: &[Ty],
        rust_ret_type: Ty,
        intrinsic: &str,
        loc: Location,
    ) -> Stmt {
        // rustc's codegen backends reject these result types with `E0511`, but Kani replaces the
        // backend, so the check is ours. Report a violation as an unsupported construct rather
        // than a compile error: a compile error aborts the whole crate, and autoharness can reach
        // an invalid instantiation that no caller in the crate makes (e.g. a generic helper
        // instantiated through another generic function; see #4926 and #4950). As an unsupported
        // construct it fails only the harnesses that reach it.
        if let Some(problem) =
            crate::intrinsics::simd_mask_problem(self.tcx, rust_arg_types[0], rust_ret_type)
        {
            return self.codegen_unimplemented_stmt(
                &format!("`{intrinsic}` with the result type `{rust_ret_type}` ({problem})"),
                loc,
                "https://github.com/model-checking/kani/issues/4950",
            );
        }
        let arg1 = fargs.remove(0);
        let arg2 = fargs.remove(0);
        let ret_typ = self.codegen_ty_stable(rust_ret_type);

        // Create the vector comparison expression
        let e = f(arg1, arg2, ret_typ);
        self.codegen_expr_to_place_stable(p, e, loc)
    }

    /// Codegen for `simd_div` and `simd_rem` intrinsics.
    /// This checks for overflow in signed integer division (i.e. when dividing the minimum integer
    /// for the type by -1). Overflow checks on floating point division are handled by CBMC, as is
    /// division by zero for both integers and floats.
    fn codegen_simd_div_with_overflow(
        &mut self,
        fargs: Vec<Expr>,
        intrinsic: &str,
        p: &Place,
        loc: Location,
    ) -> Stmt {
        let op_fun = match intrinsic {
            "simd_div" => Expr::div,
            "simd_rem" => Expr::rem,
            _ => unreachable!("expected simd_div or simd_rem"),
        };
        let base_type = fargs[0].typ().base_type().unwrap().clone();
        if base_type.is_integer() && base_type.is_signed(self.symbol_table.machine_model()) {
            let min_int_expr = base_type.min_int_expr(self.symbol_table.machine_model());
            let negative_one = Expr::int_constant(-1, base_type);
            self.codegen_simd_op_with_overflow(
                op_fun,
                |a, b| a.eq(min_int_expr.clone()).and(b.eq(negative_one.clone())),
                fargs,
                intrinsic,
                p,
                loc,
            )
        } else {
            self.binop(p, fargs, op_fun, loc)
        }
    }

    /// Intrinsics which encode a SIMD arithmetic operation with overflow check.
    /// We expand the overflow check because CBMC overflow operations don't accept array as
    /// argument.
    fn codegen_simd_op_with_overflow<F: FnOnce(Expr, Expr) -> Expr, G: Fn(Expr, Expr) -> Expr>(
        &mut self,
        op_fun: F,
        overflow_fun: G,
        mut fargs: Vec<Expr>,
        intrinsic: &str,
        p: &Place,
        loc: Location,
    ) -> Stmt {
        let a = fargs.remove(0);
        let b = fargs.remove(0);

        let a_size = a.typ().len().unwrap();
        let b_size = b.typ().len().unwrap();
        assert_eq!(a_size, b_size, "expected same length vectors");

        let mut check = Expr::bool_false();
        for i in 0..a_size {
            // create expression
            let index = Expr::int_constant(i, Type::ssize_t());
            let v_a = a.clone().index_array(index.clone());
            let v_b = b.clone().index_array(index);
            check = check.or(overflow_fun(v_a, v_b));
        }
        let check_stmt = self.codegen_assert_assume(
            check.not(),
            PropertyClass::ArithmeticOverflow,
            format!("attempt to compute {intrinsic} which would overflow").as_str(),
            loc,
        );
        let res = op_fun(a, b);
        let expr_place = self.codegen_expr_to_place_stable(p, res, loc);
        Stmt::block(vec![check_stmt, expr_place], loc)
    }

    /// Intrinsics which encode a SIMD bitshift.
    /// Also checks for valid shift distance. Shifts on an integer of type T are UB if shift
    /// distance < 0 or >= T::BITS.
    fn codegen_simd_shift_with_distance_check(
        &mut self,
        mut fargs: Vec<Expr>,
        intrinsic: &str,
        p: &Place,
        loc: Location,
    ) -> Stmt {
        let values = fargs.remove(0);
        let distances = fargs.remove(0);

        let values_len = values.typ().len().unwrap();
        let distances_len = distances.typ().len().unwrap();
        assert_eq!(values_len, distances_len, "expected same length vectors");

        let value_type = values.typ().base_type().unwrap();
        let distance_type = distances.typ().base_type().unwrap();
        let value_width = value_type.sizeof_in_bits(&self.symbol_table);
        let value_width_expr = Expr::int_constant(value_width, distance_type.clone());
        let distance_is_signed = distance_type.is_signed(self.symbol_table.machine_model());

        let mut excessive_check = Expr::bool_false();
        let mut negative_check = Expr::bool_false();
        for i in 0..distances_len {
            let index = Expr::int_constant(i, Type::ssize_t());
            let distance = distances.clone().index_array(index);
            let excessive_distance_cond = distance.clone().ge(value_width_expr.clone());
            excessive_check = excessive_check.or(excessive_distance_cond);
            if distance_is_signed {
                let negative_distance_cond = distance.is_negative();
                negative_check = negative_check.or(negative_distance_cond);
            }
        }
        let excessive_check_stmt = self.codegen_assert_assume(
            excessive_check.not(),
            PropertyClass::ArithmeticOverflow,
            format!("attempt {intrinsic} with excessive shift distance").as_str(),
            loc,
        );

        let op_fun = match intrinsic {
            "simd_shl" => Expr::shl,
            "simd_shr" => {
                if distance_is_signed {
                    Expr::ashr
                } else {
                    Expr::lshr
                }
            }
            _ => unreachable!("expected a simd shift intrinsic"),
        };
        let res = op_fun(values, distances);
        let expr_place = self.codegen_expr_to_place_stable(p, res, loc);

        if distance_is_signed {
            let negative_check_stmt = self.codegen_assert_assume(
                negative_check.not(),
                PropertyClass::ArithmeticOverflow,
                format!("attempt {intrinsic} with negative shift distance").as_str(),
                loc,
            );
            Stmt::block(vec![excessive_check_stmt, negative_check_stmt, expr_place], loc)
        } else {
            Stmt::block(vec![excessive_check_stmt, expr_place], loc)
        }
    }

    /// `simd_shuffle` constructs a new vector from the elements of two input
    /// vectors, choosing values according to an input array of indexes. See
    /// https://doc.rust-lang.org/std/intrinsics/simd/fn.simd_shuffle.html
    ///
    /// We check that:
    ///  1. The return type length is equal to the expected length (`n`) of the
    ///     `simd_shuffle` operation.
    ///  2. The return type's subtype is equal to the vector's subtype (i.e.,
    ///     the 1st argument). Both input vectors are guaranteed to be of the
    ///     same type when they get here due to the `simd_shuffle` definition.
    ///
    /// In the case of some SIMD intrinsics, the backend is responsible for
    /// performing this and similar checks, and erroring out if it proceeds.
    ///
    /// TODO: Check that `indexes` contains constant values which are within the
    /// expected bounds. See
    /// <https://github.com/model-checking/kani/issues/1960> for more details.
    fn codegen_intrinsic_simd_shuffle(
        &mut self,
        mut fargs: Vec<Expr>,
        p: &Place,
        rust_arg_types: &[Ty],
        rust_ret_type: Ty,
        n: u64,
        span: Span,
    ) -> Stmt {
        // vector, size n: translated as vector types which cbmc treats as arrays
        let vec1 = fargs.remove(0);
        let vec2 = fargs.remove(0);
        // [u32; n]: translated wrapped in a struct
        let indexes = fargs.remove(0);

        let loc = self.codegen_span_stable(span);
        let (_, vec_subtype) = self.simd_size_and_type(rust_arg_types[0]);
        let (ret_type_len, ret_type_subtype) = self.simd_size_and_type(rust_ret_type);
        if ret_type_len != n {
            return self.codegen_unimplemented_stmt(
                &format!(
                    "`simd_shuffle` with the result type `{rust_ret_type}` ({ret_type_len} lanes for a {n}-lane shuffle)"
                ),
                loc,
                "https://github.com/model-checking/kani/issues/new/choose",
            );
        }
        if vec_subtype != ret_type_subtype {
            return self.codegen_unimplemented_stmt(
                &format!(
                    "`simd_shuffle` with the result type `{rust_ret_type}` (the input `{}` has `{vec_subtype}` lanes)",
                    rust_arg_types[0]
                ),
                loc,
                "https://github.com/model-checking/kani/issues/new/choose",
            );
        }

        // An unsigned type here causes an invariant violation in CBMC.
        // Issue: https://github.com/diffblue/cbmc/issues/6298
        let st_rep = Type::ssize_t();

        let elems = (0..n)
            .map(|i| {
                let idx = Expr::int_constant(i, st_rep.clone());
                // Must not use `indexes.index(i)` directly, because codegen wraps arrays in struct
                self.codegen_idx_array(indexes.clone(), idx).cast_to(st_rep.clone())
            })
            .collect();
        let cbmc_ret_ty = self.codegen_ty_stable(rust_ret_type);
        let shuffle_vector = Expr::shuffle_vector(vec1, vec2, elems);
        assert_eq!(*shuffle_vector.typ(), cbmc_ret_ty);
        self.codegen_expr_to_place_stable(p, shuffle_vector, loc)
    }

    /// A volatile load of a memory location:
    /// <https://doc.rust-lang.org/std/ptr/fn.read_volatile.html>
    ///
    /// Undefined behavior if any of these conditions are violated:
    ///  * For non-ZSTs, `src` must be valid for reads (done by `--pointer-check`)
    ///  * `src` must be properly aligned (done by `align_check` below)
    ///
    /// TODO: Add a check for the condition:
    ///  * `src` must point to a properly initialized value of type `T`
    ///    See <https://github.com/model-checking/kani/issues/920> for more details
    fn codegen_volatile_load(
        &mut self,
        mut fargs: Vec<Expr>,
        farg_types: &[Ty],
        p: &Place,
        loc: Location,
    ) -> Stmt {
        let src = fargs.remove(0);
        let src_typ = farg_types[0];
        let align = self.is_ptr_aligned(src_typ, src.clone());
        let align_check = self.codegen_assert_assume(
            align,
            PropertyClass::SafetyCheck,
            "`src` must be properly aligned",
            loc,
        );
        let pointee_type = pointee_type_stable(src_typ).unwrap();
        let expr = if self.is_zst_stable(pointee_type) {
            // ZST reads do not access memory, but still require alignment and a valid value.
            if self.layout_of_stable(pointee_type).is_uninhabited() {
                let validity_check = self.codegen_assert_assume_false(
                    PropertyClass::SafetyCheck,
                    VOLATILE_LOAD_UNINHABITED,
                    loc,
                );
                return Stmt::block(vec![align_check, validity_check], loc);
            }
            let typ = self.codegen_ty_stable(pointee_type);
            Expr::init_unit(typ, &self.symbol_table)
        } else {
            src.dereference()
        };
        let res_stmt = self.codegen_expr_to_place_stable(p, expr, loc);
        Stmt::block(vec![align_check, res_stmt], loc)
    }

    /// A volatile write of a memory location:
    /// <https://doc.rust-lang.org/std/ptr/fn.write_volatile.html>
    ///
    /// Undefined behavior if any of these conditions are violated:
    ///  * `dst` must be valid for writes (done by `--pointer-check`)
    ///  * `dst` must be properly aligned (done by `align_check` below)
    fn codegen_volatile_store(
        &mut self,
        mut fargs: Vec<Expr>,
        farg_types: &[Ty],
        loc: Location,
    ) -> Stmt {
        let dst = fargs.remove(0);
        let src = fargs.remove(0);
        let dst_typ = farg_types[0];
        let align = self.is_ptr_aligned(dst_typ, dst.clone());
        let align_check = self.codegen_assert_assume(
            align,
            PropertyClass::SafetyCheck,
            "`dst` must be properly aligned",
            loc,
        );
        if self.is_zst_stable(pointee_type_stable(dst_typ).unwrap()) {
            // do not attempt to dereference (and assign) a ZST
            align_check
        } else {
            let expr = dst.dereference().assign(src, loc);
            Stmt::block(vec![align_check, expr], loc)
        }
    }

    /// Sets `count * size_of::<T>()` bytes of memory starting at `dst` to `val`
    /// <https://doc.rust-lang.org/std/ptr/fn.write_bytes.html>
    ///
    /// Undefined behavior if any of these conditions are violated:
    ///  * `dst` must be valid for writes (done by memset writable check)
    ///  * `dst` must be properly aligned (done by `align_check` below)
    ///
    /// In addition, we check that computing `bytes` (i.e., the third argument
    /// for the `memset` call) would not overflow
    fn codegen_write_bytes(
        &mut self,
        mut fargs: Vec<Expr>,
        farg_types: &[Ty],
        loc: Location,
    ) -> Stmt {
        let dst = fargs.remove(0).cast_to(Type::void_pointer());
        let val = fargs.remove(0).cast_to(Type::c_int());
        let count = fargs.remove(0);

        // Check that `dst` must be properly aligned
        let dst_typ = farg_types[0];
        let align = self.is_ptr_aligned(dst_typ, dst.clone());
        let align_check = self.codegen_assert_assume(
            align,
            PropertyClass::SafetyCheck,
            "`dst` must be properly aligned",
            loc,
        );

        // Check that computing `count` in bytes would not overflow
        let (count_bytes, overflow_check) = self.count_in_bytes(
            count.clone(),
            pointee_type_stable(dst_typ).unwrap(),
            Type::size_t(),
            "write_bytes",
            loc,
        );

        let memset_call = BuiltinFn::Memset.call(vec![dst, val, count_bytes], loc);
        Stmt::if_then_else(
            count.clone().gt(Expr::int_constant(0, count.typ().clone())),
            Stmt::block(vec![align_check, overflow_check, memset_call.as_stmt(loc)], loc),
            None,
            loc,
        )
    }

    /// Computes (multiplies) the equivalent of a memory-related number (e.g., an offset) in bytes.
    /// Because this operation may result in an arithmetic overflow, it includes an overflow check.
    /// Returns a tuple with:
    ///  * The result expression of the computation.
    ///  * An assertion statement to ensure the operation has not overflowed.
    pub fn count_in_bytes(
        &mut self,
        count: Expr,
        ty: Ty,
        res_ty: Type,
        intrinsic: &str,
        loc: Location,
    ) -> (Expr, Stmt) {
        assert!(res_ty.is_integer());
        let layout = self.layout_of_stable(ty);
        let size_of_elem = Expr::int_constant(layout.size.bytes(), res_ty)
            .with_size_of_annotation(self.codegen_ty_stable(ty));
        let size_of_count_elems = count.mul_overflow(size_of_elem);
        let message =
            format!("{intrinsic}: attempt to compute number in bytes which would overflow");
        let assert_stmt = self.codegen_assert_assume(
            size_of_count_elems.overflowed.not(),
            PropertyClass::ArithmeticOverflow,
            message.as_str(),
            loc,
        );
        (size_of_count_elems.result, assert_stmt)
    }

    /// Generates an expression `(ptr as usize) % align_of(T) == 0`
    /// to determine if a pointer `ptr` with pointee type `T` is aligned.
    fn is_ptr_aligned(&mut self, ty: Ty, ptr: Expr) -> Expr {
        // Ensure `typ` is a pointer, then extract the pointee type
        assert!(ty.kind().is_raw_ptr());
        let pointee_type = pointee_type_stable(ty).unwrap();
        // Obtain the alignment for the pointee type `T`
        let layout = self.layout_of_stable(pointee_type);
        let align = Expr::int_constant(layout.align.bytes(), Type::size_t());
        // Cast the pointer to `usize` and return the alignment expression
        let cast_ptr = ptr.cast_to(Type::size_t());
        let zero = Type::size_t().zero();
        cast_ptr.rem(align).eq(zero)
    }

    /// Swaps the memory contents pointed to by arguments `x` and `y`, respectively, which is
    /// required for the `typed_swap_nonoverlapping` intrinsic.
    ///
    /// The standard library API requires that `x` and `y` are readable and writable as their
    /// (common) type (which auto-generated checks for dereferencing will take care of), and the
    /// memory regions pointed to must be non-overlapping.
    pub fn codegen_swap(&mut self, mut fargs: Vec<Expr>, farg_types: &[Ty], loc: Location) -> Stmt {
        // two parameters, and both must be raw pointers with the same base type
        assert!(fargs.len() == 2);
        assert!(farg_types[0].kind().is_raw_ptr());
        assert!(farg_types[0] == farg_types[1]);

        let x = fargs.remove(0);
        let y = fargs.remove(0);

        if self.is_zst_stable(pointee_type_stable(farg_types[0]).unwrap()) {
            // do not attempt to dereference (and assign) a ZST
            Stmt::skip(loc)
        } else {
            // if(same_object(x, y)) {
            //   assert(x + 1 <= y || y + 1 <= x);
            //   assume(x + 1 <= y || y + 1 <= x);
            // }
            let one = Expr::int_constant(1, Type::c_int());
            let non_overlapping = x
                .clone()
                .plus(one.clone())
                .le(y.clone())
                .or(y.clone().plus(one.clone()).le(x.clone()));
            let non_overlapping_check = self.codegen_assert_assume(
                non_overlapping,
                PropertyClass::SafetyCheck,
                "memory regions pointed to by `x` and `y` must not overlap",
                loc,
            );
            let non_overlapping_stmt = Stmt::if_then_else(
                x.clone().same_object(y.clone()),
                non_overlapping_check,
                None,
                loc,
            );

            // T t = *y; *y = *x; *x = t;
            let deref_y = y.clone().dereference();
            let (temp_var, assign_to_t) =
                self.decl_temp_variable(deref_y.typ().clone(), Some(deref_y), loc);
            let assign_to_y = y.dereference().assign(x.clone().dereference(), loc);
            let assign_to_x = x.dereference().assign(temp_var, loc);

            Stmt::block(vec![non_overlapping_stmt, assign_to_t, assign_to_y, assign_to_x], loc)
        }
    }

    /// Checks that the floating-point value is:
    ///     1. Finite (i.e. neither infinite nor NaN)
    ///     2. Its truncated value is in range of the target integer
    /// then performs the cast to the target type
    pub fn codegen_float_to_int_unchecked(
        &mut self,
        intrinsic: &str,
        expr: Expr,
        ty: Ty,
        place: &Place,
        res_ty: Ty,
        loc: Location,
    ) -> Stmt {
        let finite_check = self.codegen_assert_assume(
            expr.clone().is_finite(),
            PropertyClass::ArithmeticOverflow,
            format!("{intrinsic}: attempt to convert a non-finite value to an integer").as_str(),
            loc,
        );

        assert!(res_ty.kind().is_integral());
        assert!(ty.kind().is_float());
        let TyKind::RigidTy(integral_ty) = res_ty.kind() else {
            panic!(
                "Expected intrinsic `{intrinsic}` type to be `RigidTy`, but found: `{res_ty:?}`"
            );
        };
        let TyKind::RigidTy(RigidTy::Float(float_type)) = ty.kind() else {
            panic!("Expected intrinsic `{intrinsic}` type to be `Float`, but found: `{ty:?}`");
        };
        let mm = self.symbol_table.machine_model();
        let in_range = utils::codegen_in_range_expr(&expr, float_type, integral_ty, mm);

        let range_check = self.codegen_assert_assume(
            in_range,
            PropertyClass::ArithmeticOverflow,
            format!("{intrinsic}: attempt to convert a value out of range of the target integer")
                .as_str(),
            loc,
        );

        let int_type = self.codegen_ty_stable(res_ty);
        let cast = expr.cast_to(int_type);

        Stmt::block(
            vec![finite_check, range_check, self.codegen_expr_to_place_stable(place, cast, loc)],
            loc,
        )
    }
}

fn instance_args(instance: &Instance) -> GenericArgs {
    let TyKind::RigidTy(RigidTy::FnDef(_, args)) = instance.ty().kind() else {
        unreachable!(
            "Expected intrinsic `{}` type to be `FnDef`, but found: `{:?}`",
            instance.trimmed_name(),
            instance.ty()
        )
    };
    args
}
