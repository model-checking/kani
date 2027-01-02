// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
//! responsible for handling codegening places.
//!
//! a place is an expression of specifying a location in memory, like a left value. check the cases
//! in [GotocCtx::codegen_place] below.

use super::typ::TypeExt;
use crate::codegen_cprover_gotoc::GotocCtx;
use crate::codegen_cprover_gotoc::codegen::ty_stable::pointee_type;
use crate::codegen_cprover_gotoc::codegen::typ::std_pointee_type;
use crate::codegen_cprover_gotoc::utils::{dynamic_fat_ptr, slice_fat_ptr};
use crate::kani_middle::adt_names::{field_name_stable, variant_name_stable};
use cbmc::goto_program::{Expr, ExprValue, Location, Stmt, Type};
use rustc_abi::{TagEncoding, Variants};
use rustc_middle::ty::layout::LayoutOf;
use rustc_public::mir::{FieldIdx, Local, Mutability, Place, ProjectionElem};
use rustc_public::rustc_internal;
use rustc_public::ty::{RigidTy, Ty, TyKind, VariantDef, VariantIdx};
use tracing::{debug, trace, warn};

/// Tracking issue for downcasts into variants of uninhabited enums.
const UNINHABITED_ENUM_DOWNCAST_ISSUE_URL: &str =
    "https://github.com/model-checking/kani/issues/3596";

/// A projection in Kani can either be to a type (the normal case),
/// or a variant in the case of a downcast.
#[derive(Copy, Clone, Debug)]
pub enum TypeOrVariant {
    Type(Ty),
    Variant(VariantDef),
    CoroutineVariant(VariantIdx),
}

/// A struct for storing the data for passing to `codegen_unimplemented`
#[derive(Debug)]
pub struct UnimplementedData {
    /// The specific operation that is not supported
    pub operation: String,
    /// URL for issue on Kani github page
    pub bug_url: String,
    /// The resulting goto type of the operation
    pub goto_type: Type,
    /// Location of operation
    pub loc: Location,
}

impl UnimplementedData {
    pub fn new(operation: &str, bug_url: &str, goto_type: Type, loc: Location) -> Self {
        UnimplementedData {
            operation: operation.to_string(),
            bug_url: bug_url.to_string(),
            goto_type,
            loc,
        }
    }
}

/// Relevent information about a projected place (i.e. an lvalue).
#[derive(Debug)]
pub struct ProjectedPlace {
    /// The goto expression that represents the lvalue
    pub goto_expr: Expr,
    /// The MIR type of that expression. Normally a type, but can be a variant following a downcast.
    pub mir_typ_or_variant: TypeOrVariant,
    /// If a fat pointer was traversed during the projection, it is stored here.
    /// This is useful if we need to use any of its fields, for e.g. to generate a rvalue ref
    /// or to implement the `length` operation.
    pub fat_ptr_goto_expr: Option<Expr>,
    /// The MIR type of the visited fat pointer, if one was traversed during the projection.
    pub fat_ptr_mir_typ: Option<Ty>,
}

/// Getters
#[allow(dead_code)]
impl ProjectedPlace {
    pub fn goto_expr(&self) -> &Expr {
        &self.goto_expr
    }

    pub fn mir_typ_or_variant(&self) -> &TypeOrVariant {
        &self.mir_typ_or_variant
    }

    pub fn mir_typ(&self) -> Ty {
        self.mir_typ_or_variant.expect_type()
    }

    pub fn fat_ptr_goto_expr(&self) -> &Option<Expr> {
        &self.fat_ptr_goto_expr
    }

    pub fn fat_ptr_mir_typ(&self) -> &Option<Ty> {
        &self.fat_ptr_mir_typ
    }
}

/// Constructor
impl ProjectedPlace {
    fn check_expr_typ_mismatch(
        expr: &Expr,
        typ: &TypeOrVariant,
        ctx: &mut GotocCtx,
    ) -> Option<(Type, Type)> {
        match typ {
            TypeOrVariant::Type(t) => {
                let expr_ty = expr.typ().clone();
                let type_from_mir = ctx.codegen_ty_stable(*t);
                if expr_ty != type_from_mir {
                    match t.kind() {
                        // Slice references (`&[T]`) store raw pointers to the element type `T`
                        // due to pointer decay. They are fat pointers with the following repr:
                        // SliceRef { data: *T, len: usize }.
                        // In those cases, the projection will yield a pointer type.
                        TyKind::RigidTy(RigidTy::Slice(..)) | TyKind::RigidTy(RigidTy::Str)
                            if expr_ty.is_pointer()
                                && expr_ty.base_type() == type_from_mir.base_type() =>
                        {
                            None
                        }
                        // TODO: Do we really need this?
                        // https://github.com/model-checking/kani/issues/1092
                        TyKind::RigidTy(RigidTy::Dynamic(..))
                            if expr_ty.is_pointer()
                                && *expr_ty.base_type().unwrap() == type_from_mir =>
                        {
                            None
                        }
                        _ => Some((expr_ty, type_from_mir)),
                    }
                } else {
                    None
                }
            }
            // TODO: handle Variant https://github.com/model-checking/kani/issues/448
            TypeOrVariant::Variant(_) | TypeOrVariant::CoroutineVariant(_) => None,
        }
    }

    fn check_fat_ptr_typ(
        fat_ptr: &Option<Expr>,
        fat_ptr_typ: &Option<Ty>,
        ctx: &mut GotocCtx,
    ) -> bool {
        if let Some(fat_ptr) = fat_ptr {
            fat_ptr.typ().is_rust_fat_ptr(&ctx.symbol_table)
                && fat_ptr.typ() == &ctx.codegen_ty_stable(fat_ptr_typ.unwrap())
        } else {
            true
        }
    }

    pub fn try_from_ty(
        goto_expr: Expr,
        ty: Ty,
        ctx: &mut GotocCtx,
    ) -> Result<Self, Box<UnimplementedData>> {
        Self::try_new(goto_expr, TypeOrVariant::Type(ty), None, None, ctx)
    }

    pub fn try_new(
        goto_expr: Expr,
        mir_typ_or_variant: TypeOrVariant,
        fat_ptr_goto_expr: Option<Expr>,
        fat_ptr_mir_typ: Option<Ty>,
        ctx: &mut GotocCtx,
    ) -> Result<Self, Box<UnimplementedData>> {
        if let Some(fat_ptr) = &fat_ptr_goto_expr {
            assert!(
                fat_ptr.typ().is_rust_fat_ptr(&ctx.symbol_table),
                "Expected fat pointer, got {:?} in function {}",
                fat_ptr.typ(),
                ctx.current_fn().readable_name()
            );
        }
        if let Some((expr_ty, ty_from_mir)) =
            Self::check_expr_typ_mismatch(&goto_expr, &mir_typ_or_variant, ctx)
        {
            let msg = format!(
                "Unexpected type mismatch in projection:\n{goto_expr:?}\nExpr type\n{expr_ty:?}\nType from MIR\n{ty_from_mir:?}"
            );
            warn!("{}", msg);
            return Err(Box::new(UnimplementedData::new(
                "Projection mismatch",
                "https://github.com/model-checking/kani/issues/277",
                ty_from_mir,
                *goto_expr.location(),
            )));
        }

        assert!(
            Self::check_fat_ptr_typ(&fat_ptr_goto_expr, &fat_ptr_mir_typ, ctx),
            "\n{:?}\n{:?}",
            fat_ptr_goto_expr,
            fat_ptr_mir_typ
        );
        Ok(ProjectedPlace { goto_expr, mir_typ_or_variant, fat_ptr_goto_expr, fat_ptr_mir_typ })
    }
}

impl TypeOrVariant {
    pub fn expect_type(&self) -> Ty {
        match self {
            TypeOrVariant::Type(t) => *t,
            TypeOrVariant::Variant(v) => panic!("expect a type but variant is found: {v:?}"),
            TypeOrVariant::CoroutineVariant(v) => {
                panic!("expect a type but coroutine variant is found: {v:?}")
            }
        }
    }

    #[allow(dead_code)]
    pub fn expect_variant(&self) -> &VariantDef {
        match self {
            TypeOrVariant::Type(t) => panic!("expect a variant but type is found: {t:?}"),
            TypeOrVariant::Variant(v) => v,
            TypeOrVariant::CoroutineVariant(v) => {
                panic!("expect a variant but coroutine variant found {v:?}")
            }
        }
    }
}

impl GotocCtx<'_, '_> {
    /// Codegen field access for types that allow direct field projection.
    ///
    /// I.e.: Algebraic data types, closures, and coroutines.
    ///
    /// Other composite types such as array only support index projection.
    fn codegen_field(
        &mut self,
        parent_expr: Expr,
        parent_ty_or_var: TypeOrVariant,
        field_idx: FieldIdx,
        field_ty_or_var: TypeOrVariant,
    ) -> Result<Expr, Box<UnimplementedData>> {
        match parent_ty_or_var {
            TypeOrVariant::Type(parent_ty) => {
                match parent_ty.kind() {
                    TyKind::Alias(..)
                    | TyKind::RigidTy(RigidTy::Bool)
                    | TyKind::RigidTy(RigidTy::Char)
                    | TyKind::RigidTy(RigidTy::Int(_))
                    | TyKind::RigidTy(RigidTy::Uint(_))
                    | TyKind::RigidTy(RigidTy::Float(_))
                    | TyKind::RigidTy(RigidTy::FnPtr(_))
                    | TyKind::RigidTy(RigidTy::Never)
                    | TyKind::RigidTy(RigidTy::FnDef(..))
                    | TyKind::RigidTy(RigidTy::CoroutineWitness(..))
                    | TyKind::RigidTy(RigidTy::Foreign(..))
                    | TyKind::RigidTy(RigidTy::Dynamic(..))
                    | TyKind::Bound(..)
                    | TyKind::Param(..) => {
                        unreachable!("type {parent_ty:?} does not have a field")
                    }
                    TyKind::RigidTy(RigidTy::Tuple(_)) => {
                        Ok(parent_expr.member(Self::tuple_fld_name(field_idx), &self.symbol_table))
                    }
                    TyKind::RigidTy(RigidTy::Adt(def, _))
                        if rustc_internal::internal(self.tcx, def).repr().simd() =>
                    {
                        Ok(self.codegen_simd_field(
                            parent_expr,
                            field_idx,
                            field_ty_or_var.expect_type(),
                        ))
                    }
                    // if we fall here, then we are handling either a struct or a union
                    TyKind::RigidTy(RigidTy::Adt(def, _)) => {
                        let fields = def.variants_iter().next().unwrap().fields();
                        Ok(parent_expr
                            .member(field_name_stable(&fields, field_idx), &self.symbol_table))
                    }
                    TyKind::RigidTy(RigidTy::Closure(..)) => {
                        Ok(parent_expr.member(field_idx.to_string(), &self.symbol_table))
                    }
                    TyKind::RigidTy(RigidTy::Coroutine(..)) => {
                        let field_name = self.coroutine_field_name(field_idx);
                        Ok(parent_expr
                            .member("direct_fields", &self.symbol_table)
                            .member(field_name, &self.symbol_table))
                    }
                    TyKind::RigidTy(RigidTy::CoroutineClosure(def, args)) => {
                        let typ = Ty::new_coroutine_closure(def, args);
                        let goto_typ = self.codegen_ty_stable(typ);
                        Err(Box::new(UnimplementedData::new(
                            "Coroutine closures",
                            "https://github.com/model-checking/kani/issues/3783",
                            goto_typ,
                            *parent_expr.location(),
                        )))
                    }
                    TyKind::RigidTy(RigidTy::Str)
                    | TyKind::RigidTy(RigidTy::Array(_, _))
                    | TyKind::RigidTy(RigidTy::Slice(_))
                    | TyKind::RigidTy(RigidTy::RawPtr(..))
                    | TyKind::RigidTy(RigidTy::Ref(_, _, _)) => {
                        unreachable!(
                            "element of {parent_ty:?} is not accessed via field projection"
                        )
                    }
                    TyKind::RigidTy(RigidTy::Pat(..)) => {
                        // Rust itself does not allow projecting inside a pattern type, only
                        // transmuting it: see https://github.com/rust-lang/types-team/issues/126
                        // for what is currently supported. Kani does synthesize such a projection to
                        // see through the pattern type that `NonNull` wraps its address in, and
                        // codegens a pattern type as a struct with a single tuple-like field
                        // holding the constrained type, so read that field.
                        assert_eq!(
                            field_idx, 0,
                            "a pattern type only has field 0, but found {field_idx}"
                        );
                        Ok(parent_expr.member(Self::tuple_fld_name(field_idx), &self.symbol_table))
                    }
                }
            }
            // if we fall here, then we are handling an enum
            TypeOrVariant::Variant(parent_var) => {
                let fields = parent_var.fields();
                Ok(parent_expr.member(field_name_stable(&fields, field_idx), &self.symbol_table))
            }
            TypeOrVariant::CoroutineVariant(_var_idx) => {
                let field_name = self.coroutine_field_name(field_idx);
                Ok(parent_expr.member(field_name, &self.symbol_table))
            }
        }
    }

    /// This is a SIMD vector, which has 2 possible internal representations:
    /// 1- Multi-field representation (original and currently deprecated)
    ///    In this case, a field is one lane (i.e.: one element)
    ///    Example:
    /// ```ignore
    ///    pub struct i64x2(i64, i64);
    ///    fn main() {
    ///      let v = i64x2(1, 2);
    ///      assert!(v.0 == 1); // refers to the first i64
    ///      assert!(v.1 == 2);
    ///    }
    /// ```
    /// 2- Array-based representation
    ///    In this case, the projection refers to the entire array.
    /// ```ignore
    ///    pub struct i64x2([i64; 2]);
    ///    fn main() {
    ///      let v = i64x2([1, 2]);
    ///      assert!(v.0 == [1, 2]); // refers to the entire array
    ///    }
    /// ```
    ///
    /// Note that projection inside SIMD structs may eventually become illegal.
    /// See thread <https://github.com/rust-lang/stdarch/pull/1422#discussion_r1176415609>.
    ///
    /// Since the goto representation for both is the same, we use the expected type to decide
    /// what to return.
    fn codegen_simd_field(&mut self, parent_expr: Expr, field_idx: FieldIdx, field_ty: Ty) -> Expr {
        if matches!(field_ty.kind(), TyKind::RigidTy(RigidTy::Array { .. })) {
            // Array based
            assert_eq!(field_idx, 0);
            let field_typ = self.codegen_ty_stable(field_ty);
            parent_expr.reinterpret_cast(field_typ)
        } else {
            // Return the given field.
            let index_expr = Expr::int_constant(field_idx, Type::size_t());
            parent_expr.index_array(index_expr)
        }
    }

    /// If a local is a function definition, use the function item's singleton instead of the
    /// named variable.
    ///
    /// For example, the auto-generated code for Fn::call_once uses a local FnDef to call the
    /// wrapped function. A function item is zero-sized, so every value of it is the same.
    ///
    /// A pointer to a function item, or a `Box` of one, is not zero-sized: it is an ordinary
    /// variable that holds whatever address was assigned to it.
    fn codegen_local_fndef(&mut self, ty: Ty, loc: Location) -> Option<Expr> {
        match ty.kind() {
            TyKind::RigidTy(RigidTy::FnDef(def, args)) => Some(self.codegen_fndef(def, &args, loc)),
            _ => None,
        }
    }

    /// Codegen for a local
    pub fn codegen_local(&mut self, l: Local, loc: Location) -> Expr {
        let local_ty = self.local_ty_stable(l);
        // Check if the local is a function definition (see comment above)
        if let Some(fn_def) = self.codegen_local_fndef(local_ty, loc) {
            return fn_def;
        }

        // Otherwise, simply look up the local by the var name.
        let vname = self.codegen_var_name(&l);
        // Unsized-by-value arguments (`unsized_fn_params`, e.g. `fn f(self: [T])`) are
        // represented as fat pointers rather than as the (incomplete) unsized type itself.
        // See `fn_typ` and `codegen_declare_variables`.
        let typ = if self.is_unsized_by_value_arg(l) {
            self.codegen_ty_ref_stable(local_ty)
        } else {
            self.codegen_ty_stable(local_ty)
        };
        Expr::symbol_expression(vname, typ)
    }

    /// Returns true if `local` is a by-value function argument of an unsized type
    /// (via the `unsized_fn_params` feature, e.g. `fn f(self: [T])` or `fn f(self: str)`).
    ///
    /// Such arguments cannot be represented directly (the unsized type codegens to an
    /// incomplete `FlexibleArray`, which cannot be a function parameter or carry the
    /// length/vtable metadata), so Kani represents them as fat pointers.
    pub fn is_unsized_by_value_arg(&self, local: Local) -> bool {
        local >= 1
            && local <= self.current_fn().arg_count()
            && self.is_unsized(rustc_internal::internal(self.tcx, self.local_ty_stable(local)))
    }

    /// A projection is an operation that translates an lvalue to another lvalue.
    /// E.g. dereference, follow a field, etc.
    /// This function codegens a single step of a projection.
    /// `before` is the expression "before" this projection is applied;
    /// the return value is the expression after.
    fn codegen_projection(
        &mut self,
        before: Result<ProjectedPlace, Box<UnimplementedData>>,
        proj: &ProjectionElem,
        loc: Location,
    ) -> Result<ProjectedPlace, Box<UnimplementedData>> {
        let before = before?;
        trace!(?before, ?proj, "codegen_projection");
        match proj {
            ProjectionElem::Deref => {
                let base_type = before.mir_typ();
                // rustc's `ElaborateBoxDerefs` pass replaces every deref of a `Box` with a deref
                // of its raw pointer. Shims skip that pass, but the ones that touch a `Box` reach
                // its contents through the raw pointer themselves; drop elaboration does so
                // explicitly.
                assert!(!base_type.kind().is_box(), "Unexpected deref of {base_type:?}");
                let inner_goto_expr = before.goto_expr;

                let inner_mir_typ_internal =
                    std_pointee_type(rustc_internal::internal(self.tcx, base_type)).unwrap();
                let inner_mir_typ = rustc_internal::stable(inner_mir_typ_internal);
                let (fat_ptr_mir_typ, fat_ptr_goto_expr) = if self
                    .use_thin_pointer(inner_mir_typ_internal)
                {
                    (before.fat_ptr_mir_typ, before.fat_ptr_goto_expr)
                } else {
                    (Some(before.mir_typ_or_variant.expect_type()), Some(inner_goto_expr.clone()))
                };

                // Check that we have a valid trait or slice fat pointer
                if let Some(fat_ptr) = fat_ptr_goto_expr.clone() {
                    assert!(
                        fat_ptr.typ().is_rust_trait_fat_ptr(&self.symbol_table)
                            || fat_ptr.typ().is_rust_slice_fat_ptr(&self.symbol_table),
                        "Unexpected type: {:?} -- {:?}",
                        fat_ptr.typ(),
                        pointee_type(fat_ptr_mir_typ.unwrap()).unwrap().kind(),
                    );
                    assert!(
                        self.use_fat_pointer(rustc_internal::internal(
                            self.tcx,
                            pointee_type(fat_ptr_mir_typ.unwrap()).unwrap()
                        )),
                        "Unexpected type: {:?} -- {:?}",
                        fat_ptr.typ(),
                        fat_ptr_mir_typ,
                    );
                };

                let expr = match inner_mir_typ.kind() {
                    TyKind::RigidTy(RigidTy::Slice(_))
                    | TyKind::RigidTy(RigidTy::Str)
                    | TyKind::RigidTy(RigidTy::Dynamic(..)) => {
                        inner_goto_expr.member("data", &self.symbol_table)
                    }
                    // Not every unsized ADT is behind a fat pointer: one whose tail is an
                    // `extern type` has no metadata, so it is dereferenced like a sized one.
                    TyKind::RigidTy(RigidTy::Adt(..)) | TyKind::RigidTy(RigidTy::Tuple(..))
                        if self.use_fat_pointer(inner_mir_typ_internal) =>
                    {
                        // in tests/kani/Strings/os_str_reduced.rs, we see
                        // ```
                        //  p.projection = [
                        //     Deref,
                        //     Field(
                        //         field[0],
                        //         [u8],
                        //     ),
                        // ]
                        // ```
                        // This implies that the result of a deref on an ADT fat pointer
                        // should be the ADT itself. So we need the `.dereference()` here.
                        // Note that this causes problems in `codegen_rvalue_ref()`.
                        // See the comment there for more details.
                        inner_goto_expr
                            .member("data", &self.symbol_table)
                            // In the case of a vtable fat pointer, this data member is a void pointer,
                            // so ensure the pointer has the correct type before dereferencing it.
                            .cast_to(self.codegen_ty_stable(inner_mir_typ).to_pointer())
                            .dereference()
                    }
                    _ => inner_goto_expr.dereference(),
                };
                let typ = TypeOrVariant::Type(inner_mir_typ);
                ProjectedPlace::try_new(expr, typ, fat_ptr_goto_expr, fat_ptr_mir_typ, self)
            }
            ProjectionElem::Field(idx, ty) => {
                let typ = TypeOrVariant::Type(*ty);
                let expr =
                    self.codegen_field(before.goto_expr, before.mir_typ_or_variant, *idx, typ)?;
                ProjectedPlace::try_new(
                    expr,
                    typ,
                    before.fat_ptr_goto_expr,
                    before.fat_ptr_mir_typ,
                    self,
                )
            }
            ProjectionElem::Index(i) => {
                let base_type = before.mir_typ();
                let idxe = self.codegen_local(*i, loc);
                let typ = match base_type.kind() {
                    TyKind::RigidTy(RigidTy::Array(elemt, _))
                    | TyKind::RigidTy(RigidTy::Slice(elemt)) => TypeOrVariant::Type(elemt),
                    _ => unreachable!("must index an array"),
                };
                let expr = match base_type.kind() {
                    TyKind::RigidTy(RigidTy::Array(..)) => {
                        self.codegen_idx_array(before.goto_expr, idxe)
                    }
                    TyKind::RigidTy(RigidTy::Slice(..)) => before.goto_expr.index(idxe),
                    _ => unreachable!("must index an array"),
                };
                ProjectedPlace::try_new(
                    expr,
                    typ,
                    before.fat_ptr_goto_expr,
                    before.fat_ptr_mir_typ,
                    self,
                )
            }
            ProjectionElem::ConstantIndex { offset, from_end, .. } => {
                self.codegen_constant_index(before, *offset, *from_end)
            }
            ProjectionElem::Subslice { from, to, from_end } => {
                // https://rust-lang.github.io/rfcs/2359-subslice-pattern-syntax.html
                match before.mir_typ().kind() {
                    // For an array, the place is the sub-array `[T; N]` that starts at element
                    // `from`. Represent it as `*(T[N]*) &array[from]`. rustc inserts such a
                    // projection itself, e.g. in its `InvalidEnumConstruction` check of a
                    // transmute into an enum.
                    TyKind::RigidTy(RigidTy::Array(ty, len)) => {
                        let len = len.eval_target_usize().unwrap();
                        let subarray_len = if *from_end {
                            // `to` counts from the end of the array
                            len - to - from
                        } else {
                            to - from
                        };
                        let typ = Ty::try_new_array(ty, subarray_len).unwrap();
                        let goto_typ = self.codegen_ty_stable(typ);
                        let index = Expr::int_constant(*from, Type::ssize_t());
                        let expr = self
                            .codegen_idx_array(before.goto_expr, index)
                            .address_of()
                            .cast_to(goto_typ.to_pointer())
                            .dereference();
                        ProjectedPlace::try_new(
                            expr,
                            TypeOrVariant::Type(typ),
                            before.fat_ptr_goto_expr,
                            before.fat_ptr_mir_typ,
                            self,
                        )
                    }
                    TyKind::RigidTy(RigidTy::Slice(_)) => {
                        let len = if *from_end {
                            let olen = before
                                .fat_ptr_goto_expr
                                .clone()
                                .unwrap()
                                .member("len", &self.symbol_table);
                            let sum = Expr::int_constant(to + from, Type::size_t());
                            olen.sub(sum) // olen - (to + from) = olen - to - from
                        } else {
                            Expr::int_constant(to - from, Type::size_t())
                        };
                        let typ = before.mir_typ();
                        let ptr_typ = Ty::new_ptr(typ, Mutability::Not);
                        let goto_type = self.codegen_ty_stable(ptr_typ);

                        let index = Expr::int_constant(*from, Type::ssize_t());
                        let from_elem = before.goto_expr.index(index);
                        let data = from_elem.address_of();
                        let fat_ptr =
                            slice_fat_ptr(goto_type, data.clone(), len, &self.symbol_table);
                        // As after a `Deref` of a slice fat pointer, the place is the slice itself
                        // (its data pointer), since runtime MIR can project further into it.
                        ProjectedPlace::try_new(
                            data,
                            TypeOrVariant::Type(typ),
                            Some(fat_ptr),
                            Some(ptr_typ),
                            self,
                        )
                    }
                    _ => unreachable!("must be array or slice"),
                }
            }
            ProjectionElem::Downcast(idx) => {
                // downcast converts a variable of an enum type to one of its discriminated cases
                let ty = before.mir_typ();
                let ty_kind = ty.kind();
                let (case_name, type_or_variant) = match &ty_kind {
                    TyKind::RigidTy(RigidTy::Adt(def, _)) => {
                        let variant = def.variant(*idx).unwrap();
                        (variant_name_stable(variant).into(), TypeOrVariant::Variant(variant))
                    }
                    TyKind::RigidTy(RigidTy::Coroutine(..)) => {
                        let idx_internal = rustc_internal::internal(self.tcx, idx);
                        (
                            self.coroutine_variant_name(idx_internal),
                            TypeOrVariant::CoroutineVariant(*idx),
                        )
                    }
                    _ => unreachable!(
                        "cannot downcast {:?} to a variant (only enums and coroutines can)",
                        &ty.kind()
                    ),
                };
                let layout = self.layout_of(rustc_internal::internal(self.tcx, ty));
                let expr = match &layout.variants {
                    // `Variants::Empty` is the layout rustc gives to some uninhabited types,
                    // e.g. `enum E { A(!) }`. Its goto struct has no fields, so a following
                    // field projection has nothing to project into.
                    Variants::Empty => {
                        return Err(Box::new(UnimplementedData::new(
                            "Downcast into a variant of an uninhabited enum",
                            UNINHABITED_ENUM_DOWNCAST_ISSUE_URL,
                            self.codegen_ty_stable(ty),
                            *before.goto_expr.location(),
                        )));
                    }
                    Variants::Single { .. } => before.goto_expr,
                    Variants::Multiple { tag_encoding, .. } => match tag_encoding {
                        TagEncoding::Direct => {
                            let cases = if ty_kind.is_coroutine() {
                                before.goto_expr
                            } else {
                                before.goto_expr.member("cases", &self.symbol_table)
                            };
                            cases.member(case_name, &self.symbol_table)
                        }
                        TagEncoding::Niche { .. } => {
                            before.goto_expr.member(case_name, &self.symbol_table)
                        }
                    },
                };
                ProjectedPlace::try_new(
                    expr,
                    type_or_variant,
                    before.fat_ptr_goto_expr,
                    before.fat_ptr_mir_typ,
                    self,
                )
            }
            ProjectionElem::OpaqueCast(ty) => ProjectedPlace::try_new(
                before.goto_expr.cast_to(self.codegen_ty_stable(*ty)),
                TypeOrVariant::Type(*ty),
                before.fat_ptr_goto_expr,
                before.fat_ptr_mir_typ,
                self,
            ),
        }
    }

    fn is_zst_object(&self, expr: &Expr) -> bool {
        match expr.value() {
            ExprValue::Symbol { .. } => expr.typ().sizeof(&self.symbol_table) == 0,
            ExprValue::Member { lhs, .. } => self.is_zst_object(lhs),
            _ => false,
        }
    }

    /// Codegen the reference to a given place.
    /// We currently have a somewhat weird way of handling ZST.
    /// - For `*(&T)` where `T: Unsized`, the projection's `goto_expr` is a thin pointer, so we
    ///   build the fat pointer from there.
    /// - For `*(Wrapper<T>)` where `T: Unsized`, the projection's `goto_expr` returns an object,
    ///   and we need to take it's address and build the fat pointer.
    pub fn codegen_place_ref_stable(&mut self, place: &Place, loc: Location) -> Expr {
        let place_ty = self.place_ty_stable(place);
        let projection = match self.codegen_place_stable(place, loc) {
            Ok(projection) => projection,
            Err(err) => {
                // This function yields a *reference* to the place, so the stub that replaces an
                // unsupported projection has to have the reference's type (thin or fat), not the
                // place's own. `unwrap_or_return_codegen_unimplemented!` would return the latter
                // and the caller would then assign a value to a pointer-typed local.
                let ref_ty = self.codegen_ty_ref_stable(place_ty);
                return self.codegen_unimplemented_expr(
                    err.operation.as_str(),
                    ref_ty,
                    err.loc,
                    err.bug_url.as_str(),
                );
            }
        };
        if self.use_thin_pointer_stable(place_ty) {
            // For ZST objects rustc does not necessarily generate any actual objects.
            let need_not_be_an_object = self.is_zst_object(&projection.goto_expr);
            let address_of = projection.goto_expr.clone().address_of();
            if need_not_be_an_object {
                // Create a non-deterministic numeric value, assume it is non-zero and (when
                // interpreted as an address) of proper alignment for the type, and cast that
                // numeric value to a pointer type.
                let loc = projection.goto_expr.location();
                let (var, decl) =
                    self.decl_temp_variable(Type::size_t(), Some(Type::size_t().nondet()), *loc);
                let assume_non_zero =
                    Stmt::assume(var.clone().neq(Expr::int_constant(0, var.typ().clone())), *loc);
                let layout = self.layout_of_stable(place_ty);
                let alignment = Expr::int_constant(layout.align.bytes(), var.typ().clone());
                let assume_aligned = Stmt::assume(
                    var.clone().rem(alignment).eq(Expr::int_constant(0, var.typ().clone())),
                    *loc,
                );
                let cast_to_pointer_type = var.cast_to(address_of.typ().clone()).as_stmt(*loc);
                Expr::statement_expression(
                    vec![decl, assume_non_zero, assume_aligned, cast_to_pointer_type],
                    address_of.typ().clone(),
                    *loc,
                )
            } else {
                // Just return the address of the place dereferenced.
                address_of
            }
        } else if self.is_unsized_by_value_arg(place.local) && place.projection.is_empty() {
            // `&self` where `self` is an unsized-by-value argument: the reference is the
            // fat pointer that the argument is represented by (see `codegen_place_stable`).
            projection.fat_ptr_goto_expr.unwrap()
        } else if pointee_type(self.local_ty_stable(place.local)).is_some_and(|p| place_ty == p) {
            // Just return the fat pointer if this is a simple &(*local).
            projection.fat_ptr_goto_expr.unwrap()
        } else {
            // Build a new fat pointer to the place dereferenced with the metadata from the
            // original fat pointer.
            let data = projection_data_ptr(&projection);
            let fat_ptr = projection.fat_ptr_goto_expr.unwrap();
            let place_type = self.codegen_ty_ref_stable(place_ty);
            if self.use_vtable_fat_pointer_stable(place_ty) {
                let vtable = fat_ptr.member("vtable", &self.symbol_table);
                dynamic_fat_ptr(place_type, data, vtable, &self.symbol_table)
            } else {
                let len = fat_ptr.member("len", &self.symbol_table);
                slice_fat_ptr(place_type, data, len, &self.symbol_table)
            }
        }
    }

    /// Given a MIR place, generate a CBMC expression that represents it as a CBMC lvalue.
    /// A place is the rust term for an lvalue.
    /// Like in "C", a place can be a "projected": e.g. `*x.foo = bar`
    /// This function follows the MIR projection to get the final useable lvalue.
    /// If it passes through a fat pointer along the way, it stores info about it,
    /// which can be useful in reconstructing fat pointer operations.
    pub fn codegen_place_stable(
        &mut self,
        place: &Place,
        loc: Location,
    ) -> Result<ProjectedPlace, Box<UnimplementedData>> {
        debug!(?place, "codegen_place");
        let initial_expr = self.codegen_local(place.local, loc);
        let local_ty = self.local_ty_stable(place.local);
        let initial_projection = if self.is_unsized_by_value_arg(place.local) {
            // The local holds a fat pointer to the unsized value (see `codegen_local`).
            // Model the place as the pointee of that fat pointer, i.e. `*(&local)`, by
            // treating the local as a value of pointer type and applying a `Deref`
            // projection. This reuses the existing fat-pointer projection logic so that
            // reads, indexing, and `&self` recover the data pointer and length/vtable.
            let ptr_ty = Ty::new_ptr(local_ty, Mutability::Not);
            let base = ProjectedPlace::try_from_ty(initial_expr, ptr_ty, self);
            self.codegen_projection(base, &ProjectionElem::Deref, loc)
        } else {
            let initial_typ = TypeOrVariant::Type(local_ty);
            ProjectedPlace::try_new(initial_expr, initial_typ, None, None, self)
        };
        debug!(?local_ty, ?initial_projection, "codegen_place");
        let result = place
            .projection
            .iter()
            .fold(initial_projection, |accum, proj| self.codegen_projection(accum, proj, loc));
        match result {
            Err(data) => Err(Box::new(UnimplementedData::new(
                &data.operation,
                &data.bug_url,
                self.codegen_ty_stable(self.place_ty_stable(place)),
                data.loc,
            ))),
            _ => result,
        }
    }

    /// Given a projection, generate an lvalue that represents the given variant index.
    pub fn codegen_variant_lvalue(
        &mut self,
        initial_projection: ProjectedPlace,
        variant_idx: VariantIdx,
        loc: Location,
    ) -> ProjectedPlace {
        debug!(?initial_projection, ?variant_idx, "codegen_variant_lvalue");
        let downcast = ProjectionElem::Downcast(variant_idx);
        self.codegen_projection(Ok(initial_projection), &downcast, loc).unwrap()
    }

    // https://doc.rust-lang.org/nightly/nightly-rustc/rustc_middle/mir/enum.ProjectionElem.html
    // ConstantIndex
    // [−]
    // These indices are generated by slice patterns. Easiest to explain by example:
    // [X, _, .._, _, _] => { offset: 0, min_length: 4, from_end: false },
    // [_, X, .._, _, _] => { offset: 1, min_length: 4, from_end: false },
    // [_, _, .._, X, _] => { offset: 2, min_length: 4, from_end: true },
    // [_, _, .._, _, X] => { offset: 1, min_length: 4, from_end: true },
    fn codegen_constant_index(
        &mut self,
        before: ProjectedPlace,
        offset: u64,
        from_end: bool,
    ) -> Result<ProjectedPlace, Box<UnimplementedData>> {
        match before.mir_typ().kind() {
            //TODO, ask on zulip if we can ever have from_end here?
            TyKind::RigidTy(RigidTy::Array(elemt, length)) => {
                let length = length.eval_target_usize().unwrap();
                // Like rustc's codegen, ignore `min_length`: it can exceed `length` after a bounds
                // check that always fails, where GVN turns `a[i]` into `a[i of i+1]`. An
                // out-of-bounds index that is reached fails CBMC's array bounds check.
                let idx = if from_end { length.wrapping_sub(offset) } else { offset };
                let idxe = Expr::int_constant(idx, Type::ssize_t());
                let expr = self.codegen_idx_array(before.goto_expr, idxe);
                let typ = TypeOrVariant::Type(elemt);
                ProjectedPlace::try_new(
                    expr,
                    typ,
                    before.fat_ptr_goto_expr,
                    before.fat_ptr_mir_typ,
                    self,
                )
            }
            TyKind::RigidTy(RigidTy::Slice(elemt)) => {
                let idxe = self.codegen_slice_constant_index(&before, offset, from_end);
                // The base expression is a pointer to the data if the slice was reached by
                // dereferencing a fat pointer, but it is a flexible array if the slice was
                // reached by a field projection on an unsized ADT (e.g. the trailing
                // `data: [T]` field of `ArcInner<[T]>`). `Expr::index` dispatches on the type,
                // handling both.
                let expr = before.goto_expr.index(idxe);
                let typ = TypeOrVariant::Type(elemt);
                ProjectedPlace::try_new(
                    expr,
                    typ,
                    before.fat_ptr_goto_expr,
                    before.fat_ptr_mir_typ,
                    self,
                )
            }
            x => unreachable!(
                "Only expected constant index for arrays and slices: also found it for:\n\t{:?}",
                x
            ),
        }
    }

    /// The index into the slice `before` that a `ConstantIndex` with these fields stands for.
    fn codegen_slice_constant_index(
        &self,
        before: &ProjectedPlace,
        offset: u64,
        from_end: bool,
    ) -> Expr {
        let offset = Expr::int_constant(offset, Type::size_t());
        if from_end {
            let fat_ptr = before.fat_ptr_goto_expr.clone().unwrap();
            fat_ptr.member("len", &self.symbol_table).sub(offset)
        } else {
            offset
        }
    }

    /// If the projection `step` of `place` indexes a slice, whether its offset in bytes fits in an
    /// `isize`. The length in a raw slice pointer can have any value, so a bounds check does not
    /// ensure this.
    pub fn codegen_slice_index_fits_isize(
        &mut self,
        place: &Place,
        step: usize,
        loc: Location,
    ) -> Option<Expr> {
        let slice = Place { local: place.local, projection: place.projection[..step].to_vec() };
        let TyKind::RigidTy(RigidTy::Slice(elem_ty)) = self.place_ty_stable(&slice).kind() else {
            return None;
        };
        let index = match place.projection[step] {
            ProjectionElem::Index(local) => self.codegen_local(local, loc),
            ProjectionElem::ConstantIndex { offset, from_end, .. } => {
                let slice = self.codegen_place_stable(&slice, loc).ok()?;
                self.codegen_slice_constant_index(&slice, offset, from_end)
            }
            ProjectionElem::Subslice { from, .. } => Expr::int_constant(from, Type::size_t()),
            _ => return None,
        };
        let max_index =
            (isize::MAX as u64).checked_div(self.layout_of_stable(elem_ty).size.bytes());
        max_index.map(|max| index.le(Expr::int_constant(max, Type::size_t())))
    }

    pub fn codegen_idx_array(&mut self, arr: Expr, idx: Expr) -> Expr {
        arr.index_array(idx)
    }
}

/// Extract the data pointer from a projection.
/// The return type of the projection is not consistent today, so we need to specialize the
/// behavior in order to get a consistent expression that represents a pointer to the projected
/// data. The cases are:
///  - For `dyn T`, the projection already generates a pointer.
///  - For slices, the projection returns a flexible array.
///  - For structs, like `Wrapper<dyn T>`, the projection returns the object.
fn projection_data_ptr(projection: &ProjectedPlace) -> Expr {
    let proj_expr = projection.goto_expr.clone();
    if proj_expr.typ().is_pointer() {
        proj_expr
    } else if proj_expr.typ().is_array_like() {
        proj_expr.array_to_ptr()
    } else {
        proj_expr.address_of()
    }
}

/// A convenience macro that unwraps a `Result<ProjectPlace<'tcx>,
/// Err<UnimplementedData>` if it is `Ok` and returns an `codegen_unimplemented`
/// expression otherwise.
/// Note that this macro affects the control flow since it calls `return`
#[macro_export]
macro_rules! unwrap_or_return_codegen_unimplemented {
    ($ctx:expr, $pp_result:expr) => {{
        if let Err(err) = $pp_result {
            return $ctx.codegen_unimplemented_expr(
                err.operation.as_str(),
                err.goto_type,
                err.loc,
                err.bug_url.as_str(),
            );
        }
        $pp_result.unwrap()
    }};
}

/// Same as the above macro, but returns a goto program `Stmt` instead
#[macro_export]
macro_rules! unwrap_or_return_codegen_unimplemented_stmt {
    ($ctx:expr, $pp_result:expr) => {{
        if let Err(err) = $pp_result {
            return $ctx.codegen_unimplemented_stmt(
                err.operation.as_str(),
                err.loc,
                err.bug_url.as_str(),
            );
        }
        $pp_result.unwrap()
    }};
}
