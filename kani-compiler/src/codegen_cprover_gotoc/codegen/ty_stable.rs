// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
//! Stable functions involving type manipulation.
//!
//! This may for now invoke functions that use internal Rust compiler APIs.
//! While we migrate to stable APIs, this module will contain stable versions of functions from
//! `typ.rs`.

use crate::codegen_cprover_gotoc::GotocCtx;
use crate::codegen_cprover_gotoc::codegen::cache::{CacheEntry, cache_entry};
use crate::codegen_cprover_gotoc::codegen::typ::SIMD_LANES_FIELD;
use crate::kani_middle::abi::LayoutOf;
use cbmc::goto_program::{Expr, Type};
use rustc_middle::ty::layout::{LayoutOf as _, TyAndLayout};
use rustc_public::mir::mono::Instance;
use rustc_public::mir::{Local, Operand, Place, Rvalue};
use rustc_public::rustc_internal;
use rustc_public::ty::{FnSig, RigidTy, Ty, TyKind};

impl<'tcx, 'r> GotocCtx<'tcx, 'r> {
    pub fn place_ty_stable(&self, place: &Place) -> Ty {
        place.ty(self.current_fn().locals()).unwrap()
    }

    pub fn codegen_ty_stable(&mut self, ty: Ty) -> Type {
        cache_entry::<Type>(ty)
            .or_insert_with(|| self.codegen_ty(rustc_internal::internal(self.tcx, ty)))
    }

    pub fn codegen_ty_ref_stable(&mut self, ty: Ty) -> Type {
        self.codegen_ty_ref(rustc_internal::internal(self.tcx, ty))
    }

    pub fn local_ty_stable(&self, local: Local) -> Ty {
        self.current_fn().locals()[local].ty
    }

    pub fn operand_ty_stable(&self, operand: &Operand) -> Ty {
        operand.ty(self.current_fn().locals()).unwrap()
    }

    pub fn is_zst_stable(&self, ty: Ty) -> bool {
        LayoutOf::new(ty).is_zst()
    }

    pub fn layout_of_stable(&self, ty: Ty) -> TyAndLayout<'tcx> {
        self.layout_of(rustc_internal::internal(self.tcx, ty))
    }

    pub fn codegen_fndef_type_stable(&mut self, instance: Instance) -> Type {
        let func = instance.mangled_name();
        self.ensure_struct(
            format!("{func}::FnDefStruct"),
            format!("{}::FnDefStruct", instance.name()),
            |_, _| vec![],
        )
    }

    pub fn use_fat_pointer_stable(&self, pointer_ty: Ty) -> bool {
        self.use_fat_pointer(rustc_internal::internal(self.tcx, pointer_ty))
    }

    pub fn use_thin_pointer_stable(&self, pointer_ty: Ty) -> bool {
        self.use_thin_pointer(rustc_internal::internal(self.tcx, pointer_ty))
    }

    pub fn is_fat_pointer_stable(&self, pointer_ty: Ty) -> bool {
        self.is_fat_pointer(rustc_internal::internal(self.tcx, pointer_ty))
    }

    pub fn is_vtable_fat_pointer_stable(&self, pointer_ty: Ty) -> bool {
        self.is_vtable_fat_pointer(rustc_internal::internal(self.tcx, pointer_ty))
    }

    pub fn use_vtable_fat_pointer_stable(&self, pointer_ty: Ty) -> bool {
        self.use_vtable_fat_pointer(rustc_internal::internal(self.tcx, pointer_ty))
    }

    pub fn vtable_name_stable(&self, ty: Ty) -> String {
        self.vtable_name(rustc_internal::internal(self.tcx, ty))
    }

    pub fn rvalue_ty_stable(&self, rvalue: &Rvalue) -> Ty {
        rvalue.ty(self.current_fn().locals()).unwrap()
    }

    /// The type that SIMD intrinsics compute on for a value of type `ty`: the CBMC vector of the
    /// lanes for a SIMD vector, which is the type of the value unless its layout is padded (see
    /// `codegen_vector`), and the type of the value otherwise.
    pub fn codegen_simd_lanes_ty_stable(&mut self, ty: Ty) -> Type {
        if ty.kind().is_simd() {
            self.codegen_vector_lanes(rustc_internal::internal(self.tcx, ty))
        } else {
            self.codegen_ty_stable(ty)
        }
    }

    /// The lanes of the value `expr` of type `ty`: its lanes member for a SIMD vector whose
    /// layout is padded (see `codegen_vector`), and `expr` otherwise.
    pub fn simd_lanes(&mut self, ty: Ty, expr: Expr) -> Expr {
        if ty.kind().is_simd() && !self.codegen_ty_stable(ty).is_vector() {
            expr.member(SIMD_LANES_FIELD, &self.symbol_table)
        } else {
            expr
        }
    }

    /// The value of the SIMD type `ty` whose lanes are `lanes`, a CBMC vector: a struct of the
    /// lanes and of the padding if the layout of `ty` is padded (see `codegen_vector`), and
    /// `lanes` otherwise.
    pub fn simd_from_lanes(&mut self, ty: Ty, lanes: Expr) -> Expr {
        let typ = self.codegen_ty_stable(ty);
        if typ.is_vector() {
            lanes
        } else {
            Expr::struct_expr_from_values(typ, vec![lanes], &self.symbol_table)
        }
    }

    pub fn simd_size_and_type(&self, ty: Ty) -> (u64, Ty) {
        let (sz, ty) = rustc_internal::internal(self.tcx, ty).simd_size_and_type(self.tcx);
        (sz, rustc_internal::stable(ty))
    }

    pub fn codegen_enum_discr_typ_stable(&self, ty: Ty) -> Ty {
        rustc_internal::stable(self.codegen_enum_discr_typ(rustc_internal::internal(self.tcx, ty)))
    }

    pub fn codegen_function_sig_stable(&mut self, sig: FnSig) -> Type {
        let params = sig
            .inputs()
            .iter()
            .filter_map(|ty| {
                if self.is_zst_stable(*ty) { None } else { Some(self.codegen_ty_stable(*ty)) }
            })
            .collect();

        if sig.c_variadic {
            Type::variadic_code_with_unnamed_parameters(
                params,
                self.codegen_ty_stable(sig.output()),
            )
        } else {
            Type::code_with_unnamed_parameters(params, self.codegen_ty_stable(sig.output()))
        }
    }

    pub fn requires_caller_location(&self, instance: Instance) -> bool {
        let instance_internal = rustc_internal::internal(self.tcx, instance);
        instance_internal.def.requires_caller_location(self.tcx)
    }
}

/// If given type is a Ref / Raw ref, return the pointee type.
pub fn pointee_type(mir_type: Ty) -> Option<Ty> {
    match mir_type.kind() {
        TyKind::RigidTy(RigidTy::Ref(_, pointee_type, _)) => Some(pointee_type),
        TyKind::RigidTy(RigidTy::RawPtr(ty, ..)) => Some(ty),
        _ => None,
    }
}

pub fn pointee_type_stable(ty: Ty) -> Option<Ty> {
    match ty.kind() {
        TyKind::RigidTy(RigidTy::Ref(_, pointee_ty, _))
        | TyKind::RigidTy(RigidTy::RawPtr(pointee_ty, ..)) => Some(pointee_ty),
        _ => None,
    }
}
