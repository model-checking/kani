// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
use crate::codegen_cprover_gotoc::GotocCtx;
use crate::kani_middle::adt_names::{field_name, variant_name};
use cbmc::goto_program::{DatatypeComponent, Expr, Location, Parameter, Symbol, SymbolTable, Type};
use cbmc::utils::aggr_tag;
use cbmc::{InternString, InternedString};
use kani_metadata::UnstableFeature;
use rustc_abi::{
    Align, BackendRepr, BackendRepr::SimdVector, FieldIdx, FieldsShape, Float, Integer, LayoutData,
    Primitive, Size, TagEncoding, TyAndLayout, VariantIdx, VariantLayout, Variants,
};
use rustc_ast::ast::Mutability;
use rustc_index::IndexVec;
use rustc_middle::ty::Unnormalized;
use rustc_middle::ty::layout::LayoutOf;
use rustc_middle::ty::print::FmtPrinter;
use rustc_middle::ty::print::with_no_trimmed_paths;
use rustc_middle::ty::{
    self, AdtDef, Const, CoroutineArgs, CoroutineArgsExt, FloatTy, Instance, IntTy, PolyFnSig,
    TraitRef, Ty, TyCtxt, TyKind, UintTy, VariantDef, VtblEntry,
};
use rustc_middle::ty::{ExistentialTraitRef, GenericArgs};
use rustc_middle::ty::{List, TypeFoldable, TypeFolder, TypeSuperFoldable};
use rustc_public::abi::{ArgAbi, FnAbi, PassMode};
use rustc_public::mir::Body;
use rustc_public::mir::mono::Instance as InstanceStable;
use rustc_public::rustc_internal;
use rustc_public::ty::{
    Binder, ExistentialPredicate, ExistentialProjection, Region, RegionKind, RigidTy,
    Ty as StableTy,
};
use rustc_span::def_id::DefId;
use tracing::{debug, trace, warn};

/// Map the unit type to an empty struct
///
/// Mapping unit to `void` works for functions with no return type but not for variables with type
/// unit. We treat both uniformly by declaring an empty struct type: `struct Unit {}` and a global
/// variable `struct Unit VoidUnit` returned by all void functions.
const UNIT_TYPE_EMPTY_STRUCT_NAME: &str = "Unit";
pub const FN_RETURN_VOID_VAR_NAME: &str = "VoidUnit";

/// Name for the common vtable structure.
const COMMON_VTABLE_STRUCT_NAME: &str = "Kani::CommonVTable";

const VTABLE_DROP_FIELD: &str = "drop";
pub const VTABLE_SIZE_FIELD: &str = "size";
pub const VTABLE_ALIGN_FIELD: &str = "align";

/// Map the never i.e. `!` type to an empty struct.
/// The never type can appear as a function argument, e.g. in library/core/src/num/error.rs
const NEVER_TYPE_EMPTY_STRUCT_NAME: &str = "Never";

pub trait TypeExt {
    fn is_rust_fat_ptr(&self, st: &SymbolTable) -> bool;
    fn is_rust_slice_fat_ptr(&self, st: &SymbolTable) -> bool;
    fn is_rust_trait_fat_ptr(&self, st: &SymbolTable) -> bool;
    fn unit() -> Self;
}

impl TypeExt for Type {
    fn is_rust_slice_fat_ptr(&self, st: &SymbolTable) -> bool {
        match self {
            Type::Struct { components, .. } => {
                components.len() == 2
                    && components.iter().any(|x| x.name() == "data" && x.typ().is_pointer())
                    && components.iter().any(|x| x.name() == "len" && x.typ().is_integer())
            }
            Type::StructTag(tag) => st.lookup(*tag).unwrap().typ.is_rust_slice_fat_ptr(st),
            _ => false,
        }
    }

    fn is_rust_trait_fat_ptr(&self, st: &SymbolTable) -> bool {
        match self {
            Type::Struct { components, .. } => {
                components.len() == 2
                    && components.iter().any(|x| x.name() == "data" && x.typ().is_pointer())
                    && components.iter().any(|x| x.name() == "vtable" && x.typ().is_pointer())
            }
            Type::StructTag(tag) => {
                st.lookup(tag.to_string()).unwrap().typ.is_rust_trait_fat_ptr(st)
            }
            _ => false,
        }
    }

    fn is_rust_fat_ptr(&self, st: &SymbolTable) -> bool {
        self.is_rust_slice_fat_ptr(st) || self.is_rust_trait_fat_ptr(st)
    }

    fn unit() -> Self {
        // We depend on GotocCtx::codegen_ty_unit() to put the type in the symbol table.
        // We don't have access to the symbol table here to do it ourselves.
        Type::struct_tag(UNIT_TYPE_EMPTY_STRUCT_NAME)
    }
}

/// Function signatures
impl GotocCtx<'_, '_> {
    /// This method prints the details of a GotoC type, for debugging purposes.
    #[allow(unused)]
    pub(crate) fn debug_print_type_recursively(&self, ty: &Type) -> String {
        fn debug_write_type(
            ctx: &GotocCtx,
            ty: &Type,
            out: &mut impl std::fmt::Write,
            indent: usize,
        ) -> Result<(), std::fmt::Error> {
            match ty {
                Type::Array { typ, size } => {
                    write!(out, "[")?;
                    debug_write_type(ctx, typ, out, indent + 2)?;
                    write!(out, "; {size}]")?;
                }
                Type::Bool => write!(out, "bool")?,
                Type::CBitField { typ, width } => {
                    write!(out, "bitfield(")?;
                    debug_write_type(ctx, typ, out, indent + 2)?;
                    write!(out, ", {width}")?;
                }
                Type::CInteger(int_ty) => {
                    let name = match int_ty {
                        cbmc::goto_program::CIntType::Bool => "bool",
                        cbmc::goto_program::CIntType::Char => "char",
                        cbmc::goto_program::CIntType::Int => "int",
                        cbmc::goto_program::CIntType::LongInt => "long int",
                        cbmc::goto_program::CIntType::SizeT => "size_t",
                        cbmc::goto_program::CIntType::SSizeT => "ssize_t",
                    };
                    write!(out, "{name}")?;
                }
                Type::Code { .. } => write!(out, "Code")?,
                Type::Constructor => todo!(),
                Type::Double => write!(out, "f64")?,
                Type::Empty => todo!(),
                Type::FlexibleArray { .. } => todo!(),
                Type::Float => write!(out, "f32")?,
                Type::Float16 => write!(out, "f16")?,
                Type::Float128 => write!(out, "f128")?,
                Type::IncompleteStruct { .. } => todo!(),
                Type::IncompleteUnion { .. } => todo!(),
                Type::InfiniteArray { .. } => todo!(),
                Type::Integer => write!(out, "integer")?,
                Type::Pointer { typ } => {
                    write!(out, "*")?;
                    debug_write_type(ctx, typ, out, indent)?;
                }
                Type::Signedbv { width } => write!(out, "i{width}")?,
                Type::Struct { tag, components } => {
                    let pretty_name = if let Some(symbol) = ctx.symbol_table.lookup(aggr_tag(*tag))
                    {
                        symbol.pretty_name.unwrap()
                    } else {
                        "<no pretty name available>".into()
                    };
                    writeln!(out, "struct {tag} ({pretty_name}) {{")?;
                    for c in components {
                        match c {
                            DatatypeComponent::Field { name, typ } => {
                                write!(out, "{:indent$}{name}: ", "", indent = indent + 2)?;
                                debug_write_type(ctx, typ, out, indent + 2)?;
                                writeln!(out, ",")?;
                            }
                            DatatypeComponent::UnionField { name, typ, .. } => {
                                write!(out, "{:indent$}{name}: ", "", indent = indent + 2)?;
                                debug_write_type(ctx, typ, out, indent + 2)?;
                                writeln!(out, ",")?;
                            }
                            DatatypeComponent::Padding { bits, .. } => {
                                writeln!(
                                    out,
                                    "{:indent$}/* padding: {bits} bits */",
                                    "",
                                    indent = indent + 2
                                )?;
                            }
                        }
                    }
                    write!(out, "{:indent$}}}", "")?;
                }
                Type::StructTag(tag) => {
                    let ty = &ctx.symbol_table.lookup(*tag).unwrap().typ;
                    debug_write_type(ctx, ty, out, indent)?;
                }
                Type::TypeDef { name, typ } => {
                    write!(out, "typedef {{ {name}: ")?;
                    debug_write_type(ctx, typ, out, indent + 2)?;
                    write!(out, "{:indent$}}}", "")?;
                }
                Type::Union { tag, components } => {
                    let pretty_name = if let Some(symbol) = ctx.symbol_table.lookup(aggr_tag(*tag))
                    {
                        symbol.pretty_name.unwrap()
                    } else {
                        "<no pretty name available>".into()
                    };
                    writeln!(out, "union {tag} ({pretty_name}) {{ ")?;
                    for c in components {
                        match c {
                            DatatypeComponent::Field { name, typ } => {
                                write!(out, "{:indent$}{name}: ", "", indent = indent + 2)?;
                                debug_write_type(ctx, typ, out, indent + 2)?;
                                writeln!(out, ",")?;
                            }
                            DatatypeComponent::UnionField { name, typ, .. } => {
                                write!(out, "{:indent$}{name}: ", "", indent = indent + 2)?;
                                debug_write_type(ctx, typ, out, indent + 2)?;
                                writeln!(out, ",")?;
                            }
                            DatatypeComponent::Padding { bits, .. } => {
                                writeln!(
                                    out,
                                    "{:indent$}/* padding: {bits} bits */",
                                    "",
                                    indent = indent + 2
                                )?;
                            }
                        }
                    }
                    write!(out, "{:indent$}}}", "")?;
                }
                Type::UnionTag(tag) => {
                    let ty = &ctx.symbol_table.lookup(*tag).unwrap().typ;
                    debug_write_type(ctx, ty, out, indent)?;
                }
                Type::Unsignedbv { width } => write!(out, "u{width}")?,
                Type::VariadicCode { .. } => write!(out, "VariadicCode")?,
                Type::Vector { .. } => todo!(),
            }
            Ok(())
        }
        let mut out = String::new();
        debug_write_type(self, ty, &mut out, 0).unwrap();
        out
    }
}

impl<'tcx, 'r> GotocCtx<'tcx, 'r> {
    pub fn monomorphize<T>(&self, value: T) -> T
    where
        T: TypeFoldable<TyCtxt<'tcx>>,
    {
        // Instance is Some(..) only when current codegen unit is a function.
        if let Some(current_fn) = &self.current_fn {
            current_fn.instance().instantiate_mir_and_normalize_erasing_regions(
                self.tcx,
                ty::TypingEnv::fully_monomorphized(),
                ty::EarlyBinder::bind(self.tcx, value),
            )
        } else {
            // TODO: confirm with rust team there is no way to monomorphize
            // a global value.
            value
        }
    }

    /// Is the MIR type a zero-sized type.
    pub fn is_zst(&self, t: Ty<'tcx>) -> bool {
        self.layout_of(t).is_zst()
    }

    /// Is the MIR type an unsized type
    /// Unsized types can represent:
    /// 1- Types that rust cannot infer their type such as ForeignItems.
    /// 2- Types that can only be accessed via FatPointer.
    pub fn is_unsized(&self, t: Ty<'tcx>) -> bool {
        !self
            .monomorphize(t)
            .is_sized(*self.tcx.at(rustc_span::DUMMY_SP), ty::TypingEnv::fully_monomorphized())
    }

    /// Generates the type for a supertrait vtable pointer field for a vtable.
    fn trait_method_vtable_field_type(
        &mut self,
        instance: Instance<'tcx>,
        idx: usize,
    ) -> DatatypeComponent {
        // Gives a binder with function signature
        let instance = rustc_internal::stable(instance);

        // Gives an Irep Pointer object for the signature
        let fn_ty = self.codegen_dynamic_function_sig(instance);
        let fn_ptr = fn_ty.to_pointer();

        // vtable field name, i.e., 3_vol (idx_method)
        let vtable_field_name = self.vtable_field_name(idx);

        DatatypeComponent::field(vtable_field_name, fn_ptr)
    }

    pub fn trait_ref_to_dyn_trait(
        &self,
        trait_ref: TraitRef<'tcx>,
        projections: Vec<Binder<ExistentialProjection>>,
    ) -> StableTy {
        let existential_trait_ref =
            rustc_internal::stable(ExistentialTraitRef::erase_self_ty(self.tcx, trait_ref));
        let binder = Binder::dummy(ExistentialPredicate::Trait(existential_trait_ref));

        let mut predictates = vec![binder];
        predictates.extend(
            projections.into_iter().map(|proj| proj.map_bound(ExistentialPredicate::Projection)),
        );
        let rigid = RigidTy::Dynamic(predictates, Region { kind: RegionKind::ReErased });

        rustc_public::ty::Ty::from_rigid_kind(rigid)
    }

    /// Generates the type for a single field for a dynamic vtable.
    /// In particular, these fields are function pointers.
    fn trait_vptr_vtable_field_type(
        &mut self,
        idx: usize,
        trait_ref: TraitRef<'tcx>,
        projections: Vec<Binder<ExistentialProjection>>,
    ) -> DatatypeComponent {
        let dyn_trait = self.trait_ref_to_dyn_trait(trait_ref, projections);
        let vtable_ty =
            self.codegen_trait_vtable_type(rustc_internal::internal(self.tcx, dyn_trait));
        let vtable_ptr = vtable_ty.to_pointer();

        // vtable field name, i.e., 3_vol (idx_method)
        let vtable_field_name = self.vtable_field_name(idx);

        DatatypeComponent::field(vtable_field_name, vtable_ptr)
    }

    /// Generates a vtable that looks like this:
    ///   struct io::error::vtable {
    ///      void *drop_in_place;
    ///      size_t size;
    ///      size_t align;
    ///      int (*f)(int) f1;
    ///      ...
    ///   }
    /// Ensures that the vtable is added to the symbol table.
    fn codegen_trait_vtable_type(&mut self, t: ty::Ty<'tcx>) -> Type {
        let struct_name = self.vtable_name(t);
        let pretty_name = format!("{}::vtable", self.ty_pretty_name(t));
        self.ensure_struct(&struct_name, pretty_name, |ctx, _| ctx.trait_vtable_field_types(t))
    }

    /// This will codegen the trait data type. Since this is unsized, we just create a typedef.
    ///
    /// This is relevant when generating the layout of unsized types like `RcBox`.
    /// ```
    /// struct RcBox<T: ?Sized> {
    ///     strong: Cell<usize>,
    ///     weak: Cell<usize>,
    ///     value: T,
    /// }
    /// ```
    ///
    /// This behaviour is similar to slices, and `value` is not a pointer.
    /// `value` is the concrete object in memory which was casted to an unsized type.
    pub fn codegen_trait_data(&mut self, t: ty::Ty<'tcx>) -> Type {
        let name = self.normalized_trait_name(t);
        let inner_name = name.clone() + "Inner";
        debug!(typ=?t, kind=?t.kind(), %name, %inner_name,
                "codegen_trait_data_type");
        self.ensure(inner_name.clone(), |_ctx, _| {
            Symbol::typedef(
                &inner_name,
                &inner_name,
                Type::unit().to_typedef(inner_name.clone()),
                Location::None,
            )
        });
        Type::unit().to_typedef(inner_name)
    }

    /// Codegen the pointer type for a concrete object that implements the trait object.
    /// I.e.: A trait object is a fat pointer which contains a pointer to a concrete object
    /// and a pointer to its vtable. This method returns a type for the first pointer.
    pub fn codegen_trait_data_pointer(&mut self, typ: ty::Ty<'tcx>) -> Type {
        assert!(self.use_vtable_fat_pointer(typ));
        self.codegen_ty(typ).to_pointer()
    }

    /// A reference to a `Struct<dyn T>` { .., data: T} is translated to
    /// struct RefToTrait {
    ///     `Struct<dyn T>* data`;
    ///     `Metadata<dyn T>* vtable;`
    /// }
    /// Note: T is a `typedef` but data represents the space in memory occupied by
    /// the concrete type. We just don't know its size during compilation time.
    fn codegen_trait_fat_ptr_type(
        &mut self,
        pointee_type: ty::Ty<'tcx>,
        trait_type: ty::Ty<'tcx>,
    ) -> Type {
        trace!(?pointee_type, ?trait_type, "codegen_trait_fat_ptr_type");
        let name = self.ty_mangled_name(pointee_type).to_string() + "::FatPtr";
        let pretty_name = format!("{}::FatPtr", self.ty_pretty_name(pointee_type));
        let data_type = self.codegen_ty(pointee_type).to_pointer();
        self.ensure_struct(&name, &pretty_name, |ctx, _| {
            // At this point in time, the vtable hasn't been codegen yet.
            // However, all we need to know is its name, which we do know.
            // See the comment on codegen_ty_ref.
            let vtable_name = ctx.vtable_name(trait_type);
            vec![
                DatatypeComponent::field("data", data_type),
                DatatypeComponent::field("vtable", Type::struct_tag(vtable_name).to_pointer()),
            ]
        })
    }

    /// `drop_in_place` is a function with type &self -> (), the vtable for
    /// dynamic trait objects needs a pointer to it
    pub fn trait_vtable_drop_type(&mut self, t: ty::Ty<'tcx>) -> Type {
        Type::code_with_unnamed_parameters(vec![self.codegen_ty(t).to_pointer()], Type::unit())
            .to_pointer()
    }

    /// Given a trait of type `t`, determine the fields of the struct that will implement its vtable.
    ///
    /// The order of fields (i.e., the layout of a vtable) is not guaranteed by the compiler.
    /// We follow the order from the `TyCtxt::COMMON_VTABLE_ENTRIES`.
    fn trait_vtable_field_types(&mut self, t: ty::Ty<'tcx>) -> Vec<DatatypeComponent> {
        let mut vtable_base = common_vtable_fields(self.trait_vtable_drop_type(t));
        if let ty::Dynamic(binder, _) = t.kind() {
            // The virtual methods on the trait ref. Some auto traits have no methods.
            if let Some(principal) = binder.principal() {
                let poly = principal.with_self_ty(self.tcx, t);
                let poly = self.tcx.instantiate_bound_regions_with_erased(poly);
                let poly = self.tcx.erase_and_anonymize_regions(poly);
                let mut flds = self
                    .tcx
                    .vtable_entries(poly)
                    .unwrap_or_else(|guar| guar.raise_fatal())
                    .iter()
                    .cloned()
                    .enumerate()
                    .filter_map(|(idx, entry)| match entry {
                        VtblEntry::Method(instance) => {
                            Some(self.trait_method_vtable_field_type(instance, idx))
                        }
                        VtblEntry::TraitVPtr(trait_ref) => Some(self.trait_vptr_vtable_field_type(
                            idx,
                            trait_ref,
                            binder.projection_bounds().map(rustc_internal::stable).collect(),
                        )),
                        VtblEntry::MetadataDropInPlace
                        | VtblEntry::MetadataSize
                        | VtblEntry::MetadataAlign
                        | VtblEntry::Vacant => None,
                    })
                    .collect();

                vtable_base.append(&mut flds);
            }
            debug!(ty=?t, ?vtable_base, "trait_vtable_field_types");
            vtable_base
        } else {
            unreachable!("Expected to get a dynamic object here");
        }
    }

    /// Gives the name for a trait, i.e., `dyn T`. This does not work for `&dyn T`.
    pub fn normalized_trait_name(&self, t: Ty<'tcx>) -> String {
        assert!(t.is_trait(), "Type {t} must be a trait type (a dynamic type)");
        self.ty_mangled_name(t).to_string()
    }

    /// The name of the trait object type `t` in vtable restrictions (`-Z restrict-vtable`).
    ///
    /// A pointer to a trait object can be used where a pointer to a supertype is expected, e.g.
    /// a `&dyn for<'a> Fn(&'a ())` where a `&dyn Fn(&'static ())` is expected, with no new
    /// vtable (c.f. [GotocCtx::codegen_subtype_coercion]). A call through the supertype then
    /// reaches the methods of the vtable built for the subtype, so its restrictions must
    /// include them. Here, trait object types that only differ in their regions, including the
    /// higher-ranked ones, get the same name, so a call through any of them may reach the
    /// methods of every vtable built for one of them. That is a superset of the targets, which
    /// keeps the restrictions sound.
    pub fn restriction_trait_name(&self, t: Ty<'tcx>) -> String {
        assert!(t.is_trait(), "Type {t} must be a trait type (a dynamic type)");
        let t = self.tcx.erase_and_anonymize_regions(t);
        let t = t.fold_with(&mut EraseBoundRegions { tcx: self.tcx });
        self.ty_mangled_name(t).to_string()
    }

    /// Gives the vtable name for a type.
    /// In some cases, we have &T, in other cases T, so normalize.
    pub fn vtable_name(&self, t: Ty<'tcx>) -> String {
        format!("{}::vtable", self.normalized_trait_name(t))
    }

    pub fn ty_pretty_name(&self, t: Ty<'tcx>) -> InternedString {
        use crate::rustc_middle::ty::print::Print;
        use rustc_hir::def::Namespace;
        let mut printer = FmtPrinter::new(self.tcx, Namespace::TypeNS);

        // Monomorphizing the type ensures we get a cannonical form for dynamic trait
        // objects with auto traits, such as:
        //   StructTag("tag-std::boxed::Box<(dyn std::error::Error + std::marker::Send + std::marker::Sync)>") }
        //   StructTag("tag-std::boxed::Box<dyn std::error::Error + std::marker::Send + std::marker::Sync>") }
        let t = self.monomorphize(t);
        t.print(&mut printer).unwrap();
        with_no_trimmed_paths!(printer.into_buffer()).intern()
    }

    pub fn ty_mangled_name(&self, t: Ty<'tcx>) -> InternedString {
        // Crate resolution: mangled names need to be distinct across different versions
        // of the same crate that could be pulled in by dependencies. However, Kani's
        // treatment of FFI C calls assumes that we generate the same name for #[repr(C)] types
        // as the C name, so don't mangle in that case.
        // However, there was an issue with different type instantiations being given the same mangled name.
        // https://github.com/model-checking/kani/issues/1438.
        // Hence we DO mangle the type name if the type has generic type arguments, even if it's #[repr(C)].
        // This is not a restriction because C can only access non-generic types anyway.
        // TODO: Skipping name mangling is likely insufficient if a dependent crate has two versions of
        // linked C libraries
        // https://github.com/model-checking/kani/issues/450.
        // Note that #[repr(C)] types are unmangled only if the unstable c-ffi feature is enabled; otherwise,
        // we assume that this struct is a #[repr(C)] in Rust code and mangle it,
        // c.f. https://github.com/model-checking/kani/issues/4007.
        match t.kind() {
            TyKind::Adt(def, args)
                if args.is_empty()
                    && def.repr().c()
                    && self
                        .queries
                        .args()
                        .unstable_features
                        .contains(&UnstableFeature::CFfi.to_string()) =>
            {
                // For non-generic #[repr(C)] types, use the literal path instead of mangling it.
                self.tcx.def_path_str(def.did()).intern()
            }
            _ => {
                // This hash is documented to be the same no matter the crate context
                let id = self.tcx.type_id_hash(t).as_u128();
                format!("_{id}").intern()
            }
        }
    }

    #[allow(dead_code)]
    pub fn enum_union_name(&self, ty: Ty<'tcx>) -> String {
        format!("{}-union", self.ty_mangled_name(ty))
    }

    #[allow(dead_code)]
    pub fn enum_case_struct_name(&self, ty: Ty<'tcx>, case: &VariantDef) -> String {
        format!("{}::{}", self.ty_mangled_name(ty), case.name)
    }

    fn codegen_ty_raw_array(&mut self, elem_ty: Ty<'tcx>, len: Const<'tcx>) -> Type {
        let size = self.codegen_const_internal(len, None).int_constant_value().unwrap();
        let elemt = self.codegen_ty(elem_ty);
        elemt.array_of(size)
    }

    /// A foreign type is a type that rust does not know the contents of.
    /// We handle this by treating it as an incomplete struct.
    fn codegen_foreign(&mut self, ty: Ty<'tcx>, defid: DefId) -> Type {
        debug!("codegen_foreign {:?} {:?}", ty, defid);
        let name = self.ty_mangled_name(ty).intern();
        self.ensure(aggr_tag(name), |ctx, _| {
            Symbol::incomplete_struct(name, ctx.ty_pretty_name(ty))
        });
        Type::struct_tag(name)
    }

    /// Codegens the an initalizer for variables without one.
    /// By default, returns `None` which leaves the variable uninitilized.
    /// In CBMC, this translates to a NONDET value.
    /// In the future, we might want to replace this with `Poison`.
    pub fn codegen_default_initializer(&self, _e: &Expr) -> Option<Expr> {
        None
    }

    /// The unit type in Rust is an empty struct in gotoc
    pub fn codegen_ty_unit(&mut self) -> Type {
        self.ensure_struct(UNIT_TYPE_EMPTY_STRUCT_NAME, "()", |_, _| vec![])
    }

    /// The common VTable entries.
    /// A VTable is an opaque type to the compiler, but they all follow the same structure.
    /// The first three entries are always the following:
    /// 1- Function pointer to drop in place.
    /// 2- The size of the object.
    /// 3- The alignment of the object.
    /// We use this common structure to extract information out of a vtable. Since we don't have
    /// any information about the original type, we use `void*` to encode the drop fn argument type.
    pub fn codegen_ty_common_vtable(&mut self) -> Type {
        self.ensure_struct(COMMON_VTABLE_STRUCT_NAME, COMMON_VTABLE_STRUCT_NAME, |_, _| {
            let drop_type =
                Type::code_with_unnamed_parameters(vec![Type::void_pointer()], Type::unit())
                    .to_pointer();
            common_vtable_fields(drop_type)
        })
    }

    /// codegen for types. it finds a C type which corresponds to a rust type.
    /// that means [ty] has to be monomorphized before calling this function.
    ///
    /// check `rustc_ty_utils::layout::layout_of_uncached` for LLVM codegen
    ///
    /// also c.f. <https://www.ralfj.de/blog/2020/04/04/layout-debugging.html>
    ///      c.f. <https://rust-lang.github.io/unsafe-code-guidelines/introduction.html>
    pub fn codegen_ty(&mut self, ty: Ty<'tcx>) -> Type {
        // TODO: Remove all monomorphize calls
        let normalized = self
            .tcx
            .normalize_erasing_regions(ty::TypingEnv::fully_monomorphized(), Unnormalized::new(ty));
        let goto_typ = self.codegen_ty_inner(normalized);
        if let Some(tag) = goto_typ.tag() {
            self.type_map.entry(tag).or_insert_with(|| {
                debug!(mir_type=?normalized, gotoc_name=?tag, ?goto_typ,  "codegen_ty: new type");
                normalized
            });
        }
        goto_typ
    }

    fn codegen_ty_inner(&mut self, ty: Ty<'tcx>) -> Type {
        trace!(typ=?ty, "codegen_ty");
        match ty.kind() {
            ty::Int(k) => self.codegen_iint(k),
            ty::Bool => Type::c_bool(),
            ty::Char => Type::signed_int(32),
            ty::Uint(k) => self.codegen_uint(k),
            ty::Float(k) => match k {
                FloatTy::F32 => Type::float(),
                FloatTy::F64 => Type::double(),
                FloatTy::F16 => Type::float16(),
                FloatTy::F128 => Type::float128(),
            },
            ty::Adt(def, _) if def.repr().simd() => self.codegen_vector(ty),
            ty::Adt(def, subst) => {
                debug!("variants are: {:?}", def.variants());
                if def.is_struct() {
                    self.codegen_struct(ty, def, subst)
                } else if def.is_union() {
                    self.codegen_union(ty, def, subst)
                } else {
                    self.codegen_enum(ty, def, subst)
                }
            }
            ty::Foreign(defid) => self.codegen_foreign(ty, defid),
            ty::Array(et, len) => self.codegen_ty_raw_array(et, len),
            ty::Dynamic(..) => {
                // This is `dyn Trait` not a reference.
                self.codegen_trait_data(ty)
            }
            // As per zulip, a raw slice/str is a variable length array
            // https://rust-lang.zulipchat.com/#narrow/stream/182449-t-compiler.2Fhelp/topic/Memory.20layout.20of.20DST
            // &[T] -> { data: *const T, len: usize }
            // [T] -> memory location (flexible array)
            // Note: This is not valid C but CBMC seems to be ok with it.
            ty::Slice(e) => self.codegen_ty(e).flexible_array_of(),
            ty::Str => Type::unsigned_int(8).flexible_array_of(),
            ty::Ref(_, t, _) | ty::RawPtr(t, _) => self.codegen_ty_ref(t),
            ty::FnDef(def_id, args) => {
                let instance = Instance::try_resolve(
                    self.tcx,
                    ty::TypingEnv::fully_monomorphized(),
                    def_id,
                    args.skip_binder(),
                )
                .unwrap()
                .unwrap();
                self.codegen_fndef_type(instance)
            }
            ty::FnPtr(sig_tys, hdr) => {
                let sig = sig_tys.with(hdr);
                self.codegen_function_sig(sig).to_pointer()
            }
            ty::Closure(_, subst) => self.codegen_ty_closure(ty, subst),
            ty::Coroutine(..) => self.codegen_ty_coroutine(ty),
            ty::CoroutineClosure(..) => unimplemented!(
                "Kani does not yet support coroutine closures. Please post your example at https://github.com/model-checking/kani/issues/3783"
            ),
            ty::Never => self.ensure_struct(NEVER_TYPE_EMPTY_STRUCT_NAME, "!", |_, _| vec![]),
            ty::Tuple(ts) => {
                if ts.is_empty() {
                    self.codegen_ty_unit()
                } else {
                    // we do not have to do two insertions for tuple because it is impossible for
                    // finite tuples to loop.
                    self.ensure_struct(
                        self.ty_mangled_name(ty),
                        self.ty_pretty_name(ty),
                        |tcx, _| tcx.codegen_ty_tuple_fields(ty, ts),
                    )
                }
            }
            // This object has the same layout as base. For now, translate this into `(base)`.
            // The only difference is the niche.
            ty::Pat(base_ty, ..) => {
                self.ensure_struct(self.ty_mangled_name(ty), self.ty_pretty_name(ty), |tcx, _| {
                    tcx.codegen_ty_tuple_like(ty, vec![base_ty])
                })
            }
            ty::Alias(..) => {
                unreachable!("Type should've been normalized already")
            }

            // shouldn't come to here after mormomorphization
            ty::Bound(_, _) | ty::Param(_) => unreachable!("monomorphization bug"),

            // type checking remnants which shouldn't be reachable
            ty::CoroutineWitness(_, _) | ty::Infer(_) | ty::Placeholder(_) | ty::Error(_) => {
                unreachable!("remnants of type checking")
            }
            ty::UnsafeBinder(_) => todo!(
                "Implement support for UnsafeBinder https://github.com/rust-lang/rust/issues/130516"
            ),
            // View types (a view over a subset of an ADT's fields) are an incomplete rustc
            // feature that rustc's own codegen backends do not support yet.
            ty::View(..) => unimplemented!("view types are not supported by Kani"),
        }
    }

    pub(crate) fn codegen_iint(&self, k: IntTy) -> Type {
        match k {
            IntTy::I8 => Type::signed_int(8),
            IntTy::I16 => Type::signed_int(16),
            IntTy::I32 => Type::signed_int(32),
            IntTy::I64 => Type::signed_int(64),
            IntTy::I128 => Type::signed_int(128),
            IntTy::Isize => Type::ssize_t(),
        }
    }

    pub fn codegen_uint(&self, k: UintTy) -> Type {
        match k {
            UintTy::U8 => Type::unsigned_int(8),
            UintTy::U16 => Type::unsigned_int(16),
            UintTy::U32 => Type::unsigned_int(32),
            UintTy::U64 => Type::unsigned_int(64),
            UintTy::U128 => Type::unsigned_int(128),
            UintTy::Usize => Type::size_t(),
        }
    }

    fn codegen_ty_tuple_fields(
        &mut self,
        t: Ty<'tcx>,
        tys: &List<Ty<'tcx>>,
    ) -> Vec<DatatypeComponent> {
        self.codegen_ty_tuple_like(t, tys.to_vec())
    }

    fn codegen_struct_padding(
        &self,
        current_offset: Size,
        next_offset: Size,
        idx: usize,
    ) -> Option<DatatypeComponent> {
        assert!(current_offset <= next_offset);
        if current_offset < next_offset {
            // We need to pad to the next offset
            let padding_size = next_offset - current_offset;
            let name = format!("$pad{idx}");
            Some(DatatypeComponent::padding(name, padding_size.bits()))
        } else {
            None
        }
    }

    /// Adds padding to ensure that the size of the struct is a multiple of the alignment
    fn codegen_alignment_padding(
        &self,
        size: Size,
        align: Size,
        idx: usize,
    ) -> Option<DatatypeComponent> {
        let overhang = Size::from_bits(size.bits() % align.bits());
        if overhang != Size::ZERO {
            self.codegen_struct_padding(size, size + align - overhang, idx)
        } else {
            None
        }
    }

    /// generate a struct based on the layout
    /// the fields and types are determined by flds while their order is determined by layout.
    ///
    /// once the order is determined, this function also computes padding fields based on the size
    /// and the offset of each field as appropriate.
    ///
    /// * name - the name of the struct
    /// * flds - list of field name and type pairs, but the order is not specified by this list
    /// * layout - layout of the struct
    /// * initial_offset - offset which has been accumulated in parent struct, in bits
    fn codegen_struct_fields(
        &mut self,
        flds: Vec<(String, Ty<'tcx>)>,
        fields_shape: &FieldsShape<FieldIdx>,
        align: Size,
        initial_offset: Size,
    ) -> Vec<DatatypeComponent> {
        match fields_shape {
            FieldsShape::Arbitrary { offsets, in_memory_order } => {
                assert_eq!(flds.len(), offsets.len());
                assert_eq!(offsets.len(), in_memory_order.len());
                let mut final_fields = Vec::with_capacity(flds.len());
                let mut offset = initial_offset;
                for idx in fields_shape.index_by_increasing_offset() {
                    let fld_offset = offsets[rustc_abi::FieldIdx::from(idx)];
                    let (fld_name, fld_ty) = &flds[idx];
                    if let Some(padding) =
                        self.codegen_struct_padding(offset, fld_offset, final_fields.len())
                    {
                        final_fields.push(padding)
                    }
                    // we insert the actual field
                    final_fields.push(DatatypeComponent::field(fld_name, self.codegen_ty(*fld_ty)));
                    let layout = self.layout_of(*fld_ty);
                    // we compute the overall offset of the end of the current struct
                    offset = fld_offset + layout.size;
                }
                // A slice or `str` tail is a flexible array. It has to stay the last component
                // of the struct, and its size is only known at run time, so the struct gets no
                // trailing padding after it. `size_and_align_of_dst` rounds the dynamic size up
                // to the alignment instead.
                if !final_fields.last().is_some_and(|fld| fld.typ().is_flexible_array()) {
                    final_fields.extend(self.codegen_alignment_padding(
                        offset,
                        align,
                        final_fields.len(),
                    ));
                }
                final_fields
            }
            // Primitives, such as NEVER, have no fields
            FieldsShape::Primitive => vec![],
            _ => unreachable!("{}\n{fields_shape:?}", self.current_fn().readable_name()),
        }
    }

    fn codegen_ty_tuple_like(&mut self, t: Ty<'tcx>, tys: Vec<Ty<'tcx>>) -> Vec<DatatypeComponent> {
        let layout = self.layout_of(t);
        let flds: Vec<_> =
            tys.iter().enumerate().map(|(i, t)| (GotocCtx::tuple_fld_name(i), *t)).collect();
        // tuple cannot have other initial offset
        self.codegen_struct_fields(
            flds,
            &layout.layout.fields,
            Size::from_bits(layout.layout.align.bits()),
            Size::ZERO,
        )
    }

    /// A closure is a struct of all its environments. That is, a closure is
    /// just a tuple with a unique type identifier, so that Fn related traits
    /// can find its impl.
    fn codegen_ty_closure(&mut self, t: Ty<'tcx>, args: GenericArgs<'tcx>) -> Type {
        self.ensure_struct(self.ty_mangled_name(t), self.ty_pretty_name(t), |ctx, _| {
            ctx.codegen_ty_tuple_like(t, args.as_closure().upvar_tys().to_vec())
        })
    }

    /// Translate a coroutine type similarly to an enum with a variant for each suspend point.
    ///
    /// Consider the following coroutine:
    /// ```
    /// || {
    ///     let a = true;
    ///     let b = &a;
    ///     yield;
    ///     assert_eq!(b as *const _, &a as *const _);
    ///     yield;
    /// };
    /// ```
    ///
    /// Rustc compiles this to something similar to the following enum (but there are differences, see below!),
    /// as described at the top of <https://github.com/rust-lang/rust/blob/master/compiler/rustc_mir_transform/src/coroutine.rs>:
    ///
    /// ```ignore
    /// enum CoroutineEnum {
    ///     Unresumed,                        // initial state of the coroutine
    ///     Returned,                         // coroutine has returned
    ///     Panicked,                         // coroutine has panicked
    ///     Suspend0 { b: &bool, a: bool },   // state after suspending (`yield`ing) for the first time
    ///     Suspend1,                         // state after suspending (`yield`ing) for the second time
    /// }
    /// ```
    ///
    /// However, its layout may differ from normal Rust enums in the following ways:
    /// * Contrary to enums, the discriminant may not be at offset 0.
    /// * Contrary to enums, there may be other fields than the discriminant "at the top level" (outside the variants).
    ///
    /// This means that we CANNOT use the enum translation, which would be roughly as follows:
    ///
    /// ```ignore
    /// struct CoroutineEnum {
    ///     int case; // discriminant
    ///     union CoroutineEnum-union cases; // variant
    /// }
    ///
    /// union CoroutineEnum-union {
    ///     struct Unresumed variant0;
    ///     struct Returned variant1;
    ///     // ...
    /// }
    /// ```
    ///
    /// Instead, we use the following translation:
    ///
    /// ```ignore
    /// union CoroutineEnum {
    ///     struct DirectFields direct_fields;
    ///     struct Unresumed coroutine_variant_Unresumed;
    ///     struct Returned coroutine_variant_Returned;
    ///     // ...
    /// }
    ///
    /// struct DirectFields {
    ///     // padding (for bool *b in Suspend0 below)
    ///     char case;
    ///     // padding (for bool a in Suspend0 below)
    /// }
    ///
    /// struct Unresumed {
    ///     // padding (this variant has no fields)
    /// }
    ///
    /// // ...
    ///
    /// struct Suspend0 {
    ///     bool *coroutine_field_0; // variable b in the coroutine code above
    ///     // padding (for char case in DirectFields)
    ///     bool coroutine_field_1; // variable a in the coroutine code above
    /// }
    /// ```
    ///
    /// Of course, if the coroutine has any other top-level/direct fields, they'd be included in the `DirectFields` struct as well.
    fn codegen_ty_coroutine(&mut self, ty: Ty<'tcx>) -> Type {
        let coroutine_name = self.ty_mangled_name(ty);
        let pretty_name = self.ty_pretty_name(ty);
        debug!(?pretty_name, "codeged_ty_coroutine");
        self.ensure_union(self.ty_mangled_name(ty), pretty_name, |ctx, _| {
            let type_and_layout = ctx.layout_of(ty);
            let (discriminant_field, variants) = match &type_and_layout.variants {
                Variants::Multiple {
                    tag_encoding: TagEncoding::Direct,
                    tag_field,
                    variants,
                    ..
                } => (tag_field, variants),
                _ => unreachable!("Coroutines have more than one variant and use direct encoding"),
            };
            // generate a struct for the direct fields of the layout (fields that don't occur in the variants)
            let direct_fields = DatatypeComponent::Field {
                name: "direct_fields".into(),
                typ: ctx.codegen_coroutine_variant_struct(
                    coroutine_name,
                    pretty_name,
                    type_and_layout,
                    "DirectFields".into(),
                    Some((*discriminant_field).as_usize()),
                ),
            };
            let mut fields = vec![direct_fields];
            for var_idx in variants.indices() {
                let variant_name = CoroutineArgs::variant_name(var_idx).into();
                fields.push(DatatypeComponent::Field {
                    name: ctx.coroutine_variant_name(var_idx),
                    typ: ctx.codegen_coroutine_variant_struct(
                        coroutine_name,
                        pretty_name,
                        type_and_layout.for_variant(ctx, var_idx),
                        variant_name,
                        None,
                    ),
                });
            }
            fields
        })
    }

    /// Generates a struct for a variant of the coroutine.
    ///
    /// The field `discriminant_field` should be `Some(idx)` when generating the variant for the direct (top-level) fields of the coroutine.
    /// Then the field with the index `idx` will be treated as the discriminant and will be given a special name to work with the rest of the code.
    /// The field `discriminant_field` should be `None` when generating an actual variant of the coroutine because those don't contain the discriminant as a field.
    fn codegen_coroutine_variant_struct(
        &mut self,
        coroutine_name: InternedString,
        pretty_coroutine_name: InternedString,
        type_and_layout: TyAndLayout<'tcx, Ty<'tcx>>,
        variant_name: InternedString,
        discriminant_field: Option<usize>,
    ) -> Type {
        let struct_name = format!("{coroutine_name}::{variant_name}");
        let pretty_struct_name = format!("{pretty_coroutine_name}::{variant_name}");
        debug!(?pretty_struct_name, "codeged_coroutine_variant_struct");
        self.ensure_struct(struct_name, pretty_struct_name, |ctx, _| {
            let mut offset = Size::ZERO;
            let mut fields = vec![];
            for idx in type_and_layout.fields.index_by_increasing_offset() {
                // The discriminant field needs to have a special name to work with the rest of the code.
                // If discriminant_field is None, this variant does not have the discriminant as a field.
                let field_name = if Some(idx) == discriminant_field {
                    "case".into()
                } else {
                    ctx.coroutine_field_name(idx)
                };
                let field_ty = type_and_layout.field(ctx, idx).ty;
                let field_offset = type_and_layout.fields.offset(idx);
                let field_size = type_and_layout.field(ctx, idx).size;
                if let Some(padding) = ctx.codegen_struct_padding(offset, field_offset, idx) {
                    fields.push(padding);
                }
                fields.push(DatatypeComponent::Field {
                    name: field_name,
                    typ: ctx.codegen_ty(field_ty),
                });
                offset = field_offset + field_size;
            }
            fields.extend(ctx.codegen_alignment_padding(
                offset,
                Size::from_bits(type_and_layout.layout.align.bits()),
                fields.len(),
            ));
            fields
        })
    }

    pub fn coroutine_variant_name(&self, var_idx: VariantIdx) -> InternedString {
        format!("coroutine_variant_{}", CoroutineArgs::variant_name(var_idx)).into()
    }

    pub fn coroutine_field_name(&self, field_idx: usize) -> InternedString {
        format!("coroutine_field_{field_idx}").into()
    }

    /// Codegen "fat pointers" to the given `pointee_type`. These are pointers with metadata.
    ///
    /// There are three kinds of fat pointers:
    /// 1. references to slices (`matches!(pointee_type.kind(), ty::Slice(..) | ty::Str)`).
    /// 2. references to trait objects (`matches!(pointee_type.kind(), ty::Dynamic)`).
    /// 3. references to structs and tuples whose last field is a unsized object (slice / trait)
    ///    - `matches!(pointee_type.kind(), ty::Adt(..) | ty::Tuple(..) if self.is_unsized(t))
    ///
    fn codegen_fat_ptr(&mut self, pointee_type: Ty<'tcx>) -> Type {
        assert!(
            !self.use_thin_pointer(pointee_type),
            "Generating a fat pointer for a type requiring a thin pointer: {:?}",
            pointee_type.kind()
        );
        if self.use_slice_fat_pointer(pointee_type) {
            let pointer_name = match pointee_type.kind() {
                ty::Slice(..) => self.ty_mangled_name(pointee_type),
                ty::Str => "refstr".intern(),
                ty::Adt(..) | ty::Tuple(..) => {
                    format!("&{}", self.ty_mangled_name(pointee_type)).intern()
                }
                kind => unreachable!("Generating a slice fat pointer to {:?}", kind),
            };
            let pretty_name = format!("&{}", self.ty_pretty_name(pointee_type));
            let element_type = match pointee_type.kind() {
                ty::Slice(elt_type) => self.codegen_ty(elt_type),
                ty::Str => Type::unsigned_int(8),
                // For adt, see https://rust-lang.zulipchat.com/#narrow/stream/182449-t-compiler.2Fhelp
                ty::Adt(..) | ty::Tuple(..) => self.codegen_ty(pointee_type),
                kind => unreachable!("Generating a slice fat pointer to {:?}", kind),
            };
            self.ensure_struct(pointer_name, pretty_name, |_, _| {
                vec![
                    DatatypeComponent::field("data", element_type.to_pointer()),
                    DatatypeComponent::field("len", Type::size_t()),
                ]
            })
        } else if self.use_vtable_fat_pointer(pointee_type) {
            // Pointee type can either be `dyn T` or `Struct<dyn T>`.
            // The vtable for both cases is the vtable of `dyn T`.
            let trait_type = self.extract_trait_type(pointee_type).unwrap();
            self.codegen_trait_vtable_type(trait_type);
            self.codegen_trait_fat_ptr_type(pointee_type, trait_type)
        } else {
            unreachable!(
                "A pointer is either a thin pointer, slice fat pointer, or vtable fat pointer."
            );
        }
    }

    pub fn codegen_ty_ref(&mut self, pointee_type: Ty<'tcx>) -> Type {
        // Normalize pointee_type to remove projection and opaque types
        trace!(?pointee_type, "codegen_ty_ref");
        let pointee_type = self.tcx.normalize_erasing_regions(
            ty::TypingEnv::fully_monomorphized(),
            Unnormalized::new(pointee_type),
        );

        if !self.use_thin_pointer(pointee_type) {
            return self.codegen_fat_ptr(pointee_type);
        }

        match pointee_type.kind() {
            ty::Dynamic(..) | ty::Slice(_) | ty::Str => {
                unreachable!("Should have generated a fat pointer")
            }
            ty::Alias(..) => {
                unreachable!("Should have been removed by normalization")
            }

            // We have a "thin pointer", which is just a pointer
            ty::Adt(..)
            | ty::Array(..)
            | ty::Bool
            | ty::Char
            | ty::Closure(..)
            | ty::Float(_)
            | ty::Foreign(_)
            | ty::Coroutine(..)
            | ty::Int(_)
            | ty::RawPtr(_, _)
            | ty::Ref(..)
            | ty::Pat(..)
            | ty::Tuple(_)
            | ty::Uint(_) => self.codegen_ty(pointee_type).to_pointer(),

            // These types were blocking firecracker. Doing the default thing to unblock.
            // https://github.com/model-checking/kani/issues/215
            // https://github.com/model-checking/kani/issues/216
            ty::FnDef(_, _) | ty::Never => self.codegen_ty(pointee_type).to_pointer(),

            // These types were blocking stdlib. Doing the default thing to unblock.
            // https://github.com/model-checking/kani/issues/214
            ty::FnPtr(_, _) => self.codegen_ty(pointee_type).to_pointer(),

            // These types have no regression tests for them.
            // For soundness, hold off on generating them till we have test-cases.
            ty::Bound(_, _) => todo!("{:?} {:?}", pointee_type, pointee_type.kind()),
            ty::Error(_) => todo!("{:?} {:?}", pointee_type, pointee_type.kind()),
            ty::CoroutineWitness(_, _) => todo!("{:?} {:?}", pointee_type, pointee_type.kind()),
            ty::CoroutineClosure(_, _) => todo!("{:?} {:?}", pointee_type, pointee_type.kind()),
            ty::Infer(_) => todo!("{:?} {:?}", pointee_type, pointee_type.kind()),
            ty::Param(_) => todo!("{:?} {:?}", pointee_type, pointee_type.kind()),
            ty::Placeholder(_) => todo!("{:?} {:?}", pointee_type, pointee_type.kind()),
            ty::UnsafeBinder(_) => todo!(
                "Implement support for UnsafeBinder https://github.com/rust-lang/rust/issues/130516"
            ),
            ty::View(..) => unimplemented!("view types are not supported by Kani"),
        }
    }

    /// Generate code for a trait function declaration.
    ///
    /// Dynamic function calls first parameter is self which must be one of the following:
    ///
    /// As of Jul 2022:
    /// `P = &Self | &mut Self | Box<Self> | Rc<Self> | Arc<Self>`
    /// `S = P | Pin<P>`
    ///
    /// See <https://doc.rust-lang.org/reference/items/traits.html#object-safety> for more details.
    fn codegen_dynamic_function_sig(&mut self, instance: InstanceStable) -> Type {
        let mut is_first = true;
        let fn_abi = instance.fn_abi().unwrap();
        let args = self.codegen_args(instance, &fn_abi);
        let params = args
            .map(|(_, arg_abi)| {
                let arg_ty_stable = arg_abi.ty;
                let kind = arg_ty_stable.kind();
                let arg_ty = rustc_internal::internal(self.tcx, arg_ty_stable);
                if is_first {
                    is_first = false;
                    debug!(self_type=?arg_ty, ?fn_abi, "codegen_dynamic_function_sig");
                    if kind.is_ref() {
                        // Convert fat pointer to thin pointer to data portion.
                        let first_ty = pointee_type(arg_ty).unwrap();
                        self.codegen_trait_data_pointer(first_ty)
                    } else if kind.is_trait() {
                        // Convert dyn T to thin pointer.
                        self.codegen_trait_data_pointer(arg_ty)
                    } else {
                        // Codegen type with thin pointer (E.g.: Box<dyn T> -> Box<data_ptr>).
                        self.codegen_trait_receiver(arg_ty)
                    }
                } else {
                    debug!("Using type {:?} in function signature", arg_ty);
                    self.codegen_ty(arg_ty)
                }
            })
            .collect();

        Type::code_with_unnamed_parameters(params, self.codegen_ty_stable(fn_abi.ret.ty))
    }

    /// one can only apply this function to a monomorphized signature
    pub fn codegen_function_sig(&mut self, sig: PolyFnSig<'tcx>) -> Type {
        let sig = self.monomorphize(sig);
        let sig = self
            .tcx
            .normalize_erasing_late_bound_regions(ty::TypingEnv::fully_monomorphized(), sig);
        self.codegen_function_sig_stable(rustc_internal::stable(sig))
    }

    /// Creates a zero-sized struct for a FnDef.
    ///
    /// A FnDef instance in Rust is a zero-sized type, which can be passed around directly, without creating a pointer.
    /// (Rust docs: <https://doc.rust-lang.org/reference/types/function-item.html>)
    /// To mirror this in GotoC, we create a dummy struct for the function, similarly to what we do for closures.
    ///
    /// For details, see <https://github.com/model-checking/kani/pull/1338>
    pub fn codegen_fndef_type(&mut self, instance: Instance<'tcx>) -> Type {
        self.codegen_fndef_type_stable(rustc_internal::stable(instance))
    }

    /// codegen for struct
    ///
    /// they are literally codegen'ed in the corresponding way (except the order of fields might not be preserved)
    fn codegen_struct(
        &mut self,
        ty: Ty<'tcx>,
        def: AdtDef<'tcx>,
        subst: GenericArgs<'tcx>,
    ) -> Type {
        self.ensure_struct(self.ty_mangled_name(ty), self.ty_pretty_name(ty), |ctx, _| {
            let variant = &def.variants().raw[0];
            let layout = ctx.layout_of(ty);
            let align = Size::from_bits(layout.layout.align.bits());
            if def.repr().scalable() && variant.fields.len() > 1 {
                return ctx.codegen_scalable_vector_tuple_fields(variant, subst, align);
            }
            // A struct with no fields can still have a size that rustc defines, such as the
            // `x87_f80_raw` lang item (an 80-bit x87 float, 10 bytes). Its components would
            // otherwise add up to zero bits, so represent it as padding of its layout size.
            if variant.fields.is_empty() && layout.layout.size != Size::ZERO {
                return vec![DatatypeComponent::padding("$pad0", layout.layout.size.bits())];
            }
            ctx.codegen_variant_struct_fields(
                variant,
                subst,
                &layout.layout.fields,
                align,
                Size::ZERO,
            )
        })
    }

    /// The fields of a tuple of scalable vectors, such as `svint32x4_t(svint32_t, svint32_t,
    /// svint32_t, svint32_t)` in `core::arch::aarch64`.
    ///
    /// rustc lays such a tuple out as a single `SimdScalableVector` whose `FieldsShape` holds one
    /// offset however many vectors the tuple has, so `codegen_struct_fields` cannot place its
    /// fields, c.f. <https://github.com/model-checking/kani/issues/4963>. A scalable vector has no
    /// size fixed at compile time; rustc sizes it at its minimum (a 128-bit vector) and so does
    /// Kani. The members are all the same vector type, so they are placed back to back, which
    /// adds up to the size rustc reports for the tuple.
    fn codegen_scalable_vector_tuple_fields(
        &mut self,
        variant: &VariantDef,
        subst: GenericArgs<'tcx>,
        align: Size,
    ) -> Vec<DatatypeComponent> {
        let mut fields = Vec::with_capacity(variant.fields.len());
        let mut offset = Size::ZERO;
        for (idx, field) in variant.fields.iter_enumerated() {
            let fld_ty = field.ty(self.tcx, subst).skip_normalization();
            fields
                .push(DatatypeComponent::field(field_name(variant, idx), self.codegen_ty(fld_ty)));
            offset += self.layout_of(fld_ty).size;
        }
        fields.extend(self.codegen_alignment_padding(offset, align, fields.len()));
        fields
    }

    /// generate a struct representing the layout of the variant
    /// Generate a struct representing the layout of the variant.
    ///
    /// `align` is the alignment to pad the resulting struct up to. It has to be passed in because
    /// `Layout::for_variant` reports the *enum's* align for a variant (`align: parent.align`),
    /// whereas the per-variant `LayoutData` this replaced carried the variant's own; padding to the
    /// enum's align over-pads every variant and inflates the enum. Callers that hold the type's own
    /// layout (a struct, or a single-variant enum) pass its align directly, since only that
    /// respects `repr(align)`/`repr(packed)`.
    fn codegen_variant_struct_fields(
        &mut self,
        variant: &VariantDef,
        subst: GenericArgs<'tcx>,
        fields_shape: &FieldsShape<FieldIdx>,
        align: Size,
        initial_offset: Size,
    ) -> Vec<DatatypeComponent> {
        let flds: Vec<_> = variant
            .fields
            .iter_enumerated()
            .map(|(idx, f)| (field_name(variant, idx), f.ty(self.tcx, subst).skip_normalization()))
            .collect();
        self.codegen_struct_fields(flds, fields_shape, align, initial_offset)
    }

    /// The alignment a multi-variant enum's variant struct must be padded up to.
    ///
    /// A variant's own alignment is the maximum of its fields' alignments, raised to any
    /// `repr(align(N))` on the enum itself (which `max_repr_align` records) -- which is how rustc
    /// computed the per-variant `LayoutData` that `VariantLayout` replaced.
    fn variant_align(
        &mut self,
        variant: &VariantDef,
        subst: GenericArgs<'tcx>,
        enum_layout: &LayoutData<FieldIdx, VariantIdx>,
    ) -> Size {
        let fields_align = variant
            .fields
            .iter()
            .map(|f| {
                let fld_ty = f.ty(self.tcx, subst).skip_normalization();
                Size::from_bits(self.layout_of(fld_ty).align.bits())
            })
            .max()
            .unwrap_or(Size::from_bytes(1));
        let repr_align = enum_layout
            .max_repr_align
            .map_or(Size::from_bytes(1), |align| Size::from_bits(align.bits()));
        std::cmp::max(fields_align, repr_align)
    }

    /// codegen unions
    fn codegen_union(&mut self, ty: Ty<'tcx>, def: AdtDef<'tcx>, subst: GenericArgs<'tcx>) -> Type {
        let union_size = rustc_internal::stable(ty).layout().unwrap().shape().size.bits();
        let union_name = self.ty_mangled_name(ty);
        let union_pretty_name = self.ty_pretty_name(ty);
        self.ensure_union(self.ty_mangled_name(ty), self.ty_pretty_name(ty), |ctx, _| {
            let variant = &def.variants().raw[0];
            let fields_info: Vec<(String, Type, u64)> = variant
                .fields
                .iter_enumerated()
                .map(|(idx, f)| {
                    let ty = rustc_internal::stable(f.ty(ctx.tcx, subst).skip_normalization());
                    let ty_size = ty.layout().unwrap().shape().size.bits();
                    let padding_size = union_size - ty_size;
                    (field_name(variant, idx), ctx.codegen_ty_stable(ty), padding_size as u64)
                })
                .collect();
            fields_info
                .iter()
                .map(|(name, ty, padding)| {
                    let struct_name = format!("{union_name}::{name}");
                    let pretty_struct_name = format!("{union_pretty_name}::{name}");
                    let pad_name = format!("{name}_padding");
                    let padded_typ: Type = if *padding == 0 {
                        ty.clone()
                    } else {
                        let pad =
                            DatatypeComponent::Padding { name: pad_name.into(), bits: *padding };
                        ctx.ensure_struct(struct_name, pretty_struct_name, |ctx, _| {
                            // Keep the logical arm type in `unionfield` below, but represent
                            // its zero-sized payload with an empty struct. CBMC's `bits2expr`
                            // cannot rebuild an array of zero-width elements from this padded
                            // struct's bitvector (diffblue/cbmc#9487).
                            // Padding and union size both come from rustc layout. Avoid
                            // walking GOTO types: a recursive arm may still be incomplete.
                            let payload = if *padding == union_size as u64 {
                                ctx.codegen_ty_unit()
                            } else {
                                ty.clone()
                            };
                            vec![DatatypeComponent::field(name, payload), pad.clone()]
                        })
                    };
                    DatatypeComponent::unionfield(name, ty.clone(), padded_typ)
                })
                .collect()
        })
    }

    /// Mapping enums to CBMC types is rather complicated. There are a few cases to consider:
    /// 1. When there is only 0 or 1 variant, this is straightforward as the code shows
    /// 2. When there are more variants, rust might decide to apply the typical encoding which
    ///    regard enums as tagged union, or an optimized form, called niche encoding.
    ///
    /// The direct encoding is straightforward. Enums are just mapped to C as a struct of union of structs.
    /// e.g.
    ///     enum Foo {
    ///       A(T1, T2),
    ///       B(T3, T4),
    ///     }
    /// is translated to
    /// struct Foo {
    ///   isize case, // discriminant
    ///   union {
    ///     struct Foo::A {
    ///       T1 _0; T2 _1;
    ///     } A;
    ///     struct Foo::B {
    ///       T3 _0; T4 _1;
    ///     } B;
    ///   } cases;
    /// }
    ///
    /// The niche encoding is an optimization and a complication. This optimization occurs, when
    /// Rust knows certain data does not have certain values. For example, a reference is not null.
    /// In that case, the Location::none() case in Option<&'a i32> gets mapped to the null value, and the whole
    /// type is just the same as &i32. This type is translated to the following type:
    /// struct Option<&i32> {
    ///     u8 *_0;
    /// }
    /// c.f. <https://rust-lang.github.io/unsafe-code-guidelines/layout/enums.html#layout-of-a-data-carrying-enums-without-a-repr-annotation>
    fn codegen_enum(
        &mut self,
        ty: Ty<'tcx>,
        adtdef: AdtDef<'tcx>,
        subst: GenericArgs<'tcx>,
    ) -> Type {
        let pretty_name = self.ty_pretty_name(ty);
        // variants appearing in source code (in source code order)
        let source_variants = &adtdef.variants();
        let layout = self.layout_of(ty);
        // variants appearing in mir code
        match &layout.variants {
            Variants::Empty => {
                // an empty enum with no variants (its value cannot be instantiated)
                self.ensure_struct(self.ty_mangled_name(ty), pretty_name, |_, _| vec![])
            }
            Variants::Single { index } => {
                self.ensure_struct(self.ty_mangled_name(ty), pretty_name, |gcx, _| {
                    match source_variants.get(*index) {
                        None => {
                            unreachable!(
                                "Enum with no variants must be represented as Variants::Empty"
                            );
                        }
                        Some(variant) => {
                            // a single enum is pretty much like a struct
                            let layout = gcx.layout_of(ty).layout;
                            gcx.codegen_variant_struct_fields(
                                variant,
                                subst,
                                &layout.fields,
                                Size::from_bits(layout.align.bits()),
                                Size::ZERO,
                            )
                        }
                    }
                })
            }
            Variants::Multiple { tag_encoding, variants, tag_field, .. } => {
                // Contrary to coroutines, currently enums have only one field (the discriminant), the rest are in the variants:
                assert!(layout.fields.count() <= 1);
                // Contrary to coroutines, the discriminant is the first (and only) field for enums:
                assert_eq!((*tag_field).as_usize(), 0);
                match tag_encoding {
                    TagEncoding::Direct => {
                        self.ensure_struct(self.ty_mangled_name(ty), pretty_name, |gcx, name| {
                            // For direct encoding of tags, we generate a type with two fields:
                            // ```
                            // struct tag-<> { // enum type
                            //    case: <discriminant  type>,
                            //    cases: tag-<>-union,
                            // }
                            // ```
                            // The `case` field type determined by the enum representation
                            // (`#[repr]`) and it represents which variant is being used.
                            // The `cases` field is a union of all variant types where the name
                            // of each union field is the name of the corresponding discriminant.
                            let discr_t = gcx.codegen_enum_discr_typ(ty);
                            let int = gcx.codegen_ty(discr_t);
                            let discr_offset = gcx.layout_of(discr_t).size;
                            let initial_offset =
                                gcx.variant_min_offset(ty, variants.len()).unwrap_or(discr_offset);
                            let mut fields = vec![DatatypeComponent::field("case", int)];
                            if let Some(padding) =
                                gcx.codegen_struct_padding(discr_offset, initial_offset, 0)
                            {
                                fields.push(padding);
                            }
                            let union_name = format!("{name}-union");
                            let union_pretty_name = format!("{pretty_name}-union");
                            fields.push(DatatypeComponent::field(
                                "cases",
                                gcx.ensure_union(&union_name, &union_pretty_name, |ctx, name| {
                                    ctx.codegen_enum_cases(
                                        name,
                                        pretty_name,
                                        adtdef,
                                        subst,
                                        ty,
                                        initial_offset,
                                    )
                                }),
                            ));
                            // Check if any padding is needed for alignment. This is needed for
                            // https://github.com/model-checking/kani/issues/2857 for example.
                            // The union of the cases ends where its largest case struct ends:
                            // the end of that variant's last field, padded to the variant's
                            // alignment (see `codegen_enum_cases`). rustc no longer stores a
                            // variant's size (rust-lang/rust#167699), so compute it the same way.
                            let max_variant_size = adtdef
                                .variants()
                                .iter_enumerated()
                                .filter(|(_, case)| !case.fields.is_empty())
                                .map(|(idx, case)| {
                                    let end = gcx.variant_fields_end(ty, idx);
                                    let align = gcx.variant_align(case, subst, &layout.layout);
                                    end.align_to(Align::from_bytes(align.bytes()).unwrap())
                                })
                                .max()
                                .unwrap_or(Size::ZERO);
                            let max_variant_size = std::cmp::max(max_variant_size, discr_offset);
                            if let Some(padding) = gcx.codegen_alignment_padding(
                                max_variant_size,
                                Size::from_bits(layout.align.bits()),
                                fields.len(),
                            ) {
                                fields.push(padding);
                            }
                            fields
                        })
                    }
                    TagEncoding::Niche { .. } => {
                        self.codegen_enum_niche(ty, adtdef, subst, variants)
                    }
                }
            }
        }
    }

    /// Codegen an enumeration that is encoded using niche optimization.
    ///
    /// Enumerations with multiple variants and niche encoding have a
    /// specific format that can be used to optimize its layout and reduce
    /// memory consumption.
    ///
    /// The niche is a location in the entire type where some bit pattern
    /// isn't valid. The compiler uses the `untagged_variant` index to
    /// access this field.
    /// The final size and alignment is also equal to the one from the
    /// `untagged_variant`. All other variants either don't have any field,
    /// or their size is smaller than the `untagged_variant`.
    /// See <https://github.com/rust-lang/rust/issues/46213> for more details.
    ///
    /// Because of that, we usually represent these enums as simple unions
    /// where each field represent one variant. This allows them to be
    /// referred to correctly.
    ///
    /// The one exception is the case where only one variant has data.
    /// We use a struct instead because it is more performant.
    fn codegen_enum_niche(
        &mut self,
        ty: Ty<'tcx>,
        adtdef: AdtDef<'tcx>,
        subst: GenericArgs<'tcx>,
        variants: &IndexVec<VariantIdx, VariantLayout<FieldIdx>>,
    ) -> Type {
        let non_zst_count =
            variants.indices().filter(|&idx| self.variant_fields_end(ty, idx).bytes() > 0).count();
        let mangled_name = self.ty_mangled_name(ty);
        let pretty_name = self.ty_pretty_name(ty);
        tracing::trace!(?pretty_name, ?variants, ?subst, ?non_zst_count, "codegen_enum: Niche");
        if non_zst_count > 1 {
            self.ensure_union(mangled_name, pretty_name, |gcx, name| {
                gcx.codegen_enum_cases(name, pretty_name, adtdef, subst, ty, Size::ZERO)
            })
        } else {
            self.ensure_struct(mangled_name, pretty_name, |gcx, name| {
                gcx.codegen_enum_cases(name, pretty_name, adtdef, subst, ty, Size::ZERO)
            })
        }
    }

    /// The full layout of `ty`'s variant `idx`.
    ///
    /// `Variants::Multiple` stores a `VariantLayout`, which carries only the per-field offsets --
    /// no `FieldsShape` (so no field order) and no alignment. Ask rustc for the variant's own
    /// layout instead of reading the stored one, which is what `rustc_codegen_ssa` does and keeps
    /// the field ordering and alignment padding computed here identical to before.
    pub(crate) fn variant_layout(
        &self,
        ty: Ty<'tcx>,
        idx: VariantIdx,
    ) -> TyAndLayout<'tcx, Ty<'tcx>> {
        self.layout_of(ty).for_variant(self, idx)
    }

    /// Where the last field of `ty`'s variant `idx` ends: the size of the variant without trailing
    /// padding. rustc stopped storing a variant's size in rust-lang/rust#167699.
    fn variant_fields_end(&self, ty: Ty<'tcx>, idx: VariantIdx) -> Size {
        let layout = self.variant_layout(ty, idx);
        (0..layout.fields.count())
            .map(|i| layout.fields.offset(i) + layout.field(self, i).size)
            .max()
            .unwrap_or(Size::ZERO)
    }

    pub(crate) fn variant_min_offset(&self, ty: Ty<'tcx>, num_variants: usize) -> Option<Size> {
        (0..num_variants)
            .map(|i| self.variant_layout(ty, VariantIdx::from_usize(i)))
            .filter_map(|lo| {
                if lo.fields.count() == 0 {
                    None
                } else {
                    // get the offset of the leftmost field, which is the one
                    // with the least offset since we codegen fields in a struct
                    // in the order of increasing offsets. Note that this is not
                    // necessarily the 0th field since the compiler may reorder
                    // fields.
                    Some(lo.fields.offset(lo.fields.index_by_increasing_offset().next().unwrap()))
                }
            })
            .min()
    }

    pub fn codegen_prim_typ(&self, primitive: Primitive) -> Ty<'tcx> {
        match primitive {
            // A `bool` scalar is stored as a byte, like rustc's own backends do. It was
            // `Int(I8, false)` before rust-lang/rust#165481, so keep mapping it to `u8`.
            Primitive::Bool => self.tcx.types.u8,
            Primitive::Int(k, signed) => match k {
                Integer::I8 => {
                    if signed.is_signed() {
                        self.tcx.types.i8
                    } else {
                        self.tcx.types.u8
                    }
                }
                Integer::I16 => {
                    if signed.is_signed() {
                        self.tcx.types.i16
                    } else {
                        self.tcx.types.u16
                    }
                }
                Integer::I32 => {
                    if signed.is_signed() {
                        self.tcx.types.i32
                    } else {
                        self.tcx.types.u32
                    }
                }
                Integer::I64 => {
                    if signed.is_signed() {
                        self.tcx.types.i64
                    } else {
                        self.tcx.types.u64
                    }
                }
                Integer::I128 => {
                    if signed.is_signed() {
                        self.tcx.types.i128
                    } else {
                        self.tcx.types.u128
                    }
                }
            },
            Primitive::Float(f) => self.codegen_float_type(f),
            Primitive::Pointer(_) => Ty::new_ptr(self.tcx, self.tcx.types.u8, Mutability::Not),
        }
    }

    pub fn codegen_float_type(&self, f: Float) -> Ty<'tcx> {
        match f {
            Float::F16 => self.tcx.types.f16,
            Float::F32 => self.tcx.types.f32,
            Float::F64 => self.tcx.types.f64,
            Float::F128 => self.tcx.types.f128,
            // `f16b` (bfloat16) is a library type rather than a primitive, so there is no
            // `tcx.types` entry for it, and CBMC has no bfloat16 type either. rustc itself
            // declines to map this primitive back to a Rust type (`rustc_abi::layout::ty`).
            Float::F16B => unimplemented!("bfloat16 (`f16b`) is not supported by Kani"),
            // PowerPC's double-double `long double`, which only exists on PowerPC targets. Kani
            // supports none of them, and CBMC has no double-double type.
            Float::PpcF128 => {
                unimplemented!("PowerPC double-double (`ppcf128`) is not supported by Kani")
            }
            // x87's 80-bit extended precision float (`core::arch::x86::x87_f80`), a library type
            // with no `tcx.types` entry, like `f16b`. CBMC has no 80-bit float type.
            Float::X87F80 => {
                unimplemented!("x87 80-bit floats (`x87_f80`) are not supported by Kani")
            }
        }
    }

    pub fn codegen_enum_discr_typ(&self, ty: Ty<'tcx>) -> Ty<'tcx> {
        let layout = self.layout_of(ty);
        match &layout.variants {
            Variants::Multiple { tag, .. } => self.codegen_prim_typ(tag.primitive()),
            _ => unreachable!("only enum has discriminant"),
        }
    }

    /// Codegen the type for each variant represented in this enum.
    /// As an optimization, we ignore the ones that don't have any field, since they
    /// are only manipulated via discriminant operations.
    fn codegen_enum_cases(
        &mut self,
        name: InternedString,
        pretty_name: InternedString,
        def: AdtDef<'tcx>,
        subst: GenericArgs<'tcx>,
        ty: Ty<'tcx>,
        initial_offset: Size,
    ) -> Vec<DatatypeComponent> {
        let enum_layout = self.layout_of(ty).layout;
        def.variants()
            .iter_enumerated()
            .filter_map(|(i, case)| {
                if case.fields.is_empty() {
                    // Skip variant types that cannot be referenced.
                    None
                } else {
                    let variant_align = self.variant_align(case, subst, &enum_layout);
                    let case_name = variant_name(def, i);
                    Some(DatatypeComponent::field(
                        &case_name,
                        self.codegen_enum_case_struct(
                            name,
                            pretty_name,
                            &case_name,
                            case,
                            subst,
                            &self.variant_layout(ty, i).layout,
                            variant_align,
                            initial_offset,
                        ),
                    ))
                }
            })
            .collect()
    }

    // The parameters are all distinct pieces of context that `codegen_enum_cases` already holds
    // individually; grouping them would not make the call site clearer.
    #[allow(clippy::too_many_arguments)]
    fn codegen_enum_case_struct(
        &mut self,
        name: InternedString,
        pretty_name: InternedString,
        case_name: &str,
        case: &VariantDef,
        subst: GenericArgs<'tcx>,
        variant: &LayoutData<FieldIdx, VariantIdx>,
        align: Size,
        initial_offset: Size,
    ) -> Type {
        let pretty_name = format!("{pretty_name}::{case_name}");
        let case_name = format!("{name}::{case_name}");
        debug!("handling variant {}: {:?}", case_name, case);
        self.ensure_struct(&case_name, &pretty_name, |tcx, _| {
            tcx.codegen_variant_struct_fields(case, subst, &variant.fields, align, initial_offset)
        })
    }

    fn codegen_vector(&mut self, ty: Ty<'tcx>) -> Type {
        let layout = &self.layout_of(ty).layout.backend_repr();
        debug! {"handling simd with layout {:?}", layout};

        let (element, size) = match layout {
            // As of nightly-2026-08-21 the lane count is a `BackendLaneCount` (a `NonZero<u16>`)
            // rather than a bare `u64`.
            SimdVector { element, count } => (*element, count.as_u64()),
            // `core::simd::Simd` is `#[repr(simd, packed)]`, and rustc lays out a packed vector
            // whose lane count is not a power of two, such as `Simd<i16, 12>`, as memory with no
            // padding instead of as a vector. The lanes are taken from the type instead. CBMC
            // aligns a vector to 1 and Kani pads structs itself, so a vector of that many lanes has
            // the size and field offsets rustc gives the packed type.
            BackendRepr::Memory { sized: true } => {
                let (count, lane_ty) = ty.simd_size_and_type(self.tcx);
                let BackendRepr::Scalar(element) = self.layout_of(lane_ty).backend_repr else {
                    unreachable!("SIMD lane `{lane_ty}` is not a scalar")
                };
                (element, count)
            }
            _ => unreachable!("unexpected layout for SIMD type `{ty}`: {layout:?}"),
        };

        // CBMC requires a numeric vector element type, so a pointer lane is modeled as an unsigned
        // integer of the same width -- `Type::vector` asserts otherwise and took the compiler down
        // for every `Simd<*const T, N>`, c.f.
        // <https://github.com/model-checking/kani/issues/4867>. Rust's SIMD types are array-based,
        // so a value is usually built and read through a byte-level reinterpretation of the whole
        // vector (`codegen_rvalue_aggregate` and `codegen_simd_field`). The lane-wise intrinsics
        // that do reach a single lane convert at the boundary instead: `simd_insert` and
        // `simd_splat` cast the incoming pointer to the lane type, and `simd_extract` casts the lane
        // back to the pointer type. The integer lane holds CBMC's pointer encoding (object and
        // offset), so these casts keep provenance, as `ptr as usize as *const T` does. The
        // multi-field arm of `codegen_simd_field` indexes a lane without a cast; it is unreachable
        // because rustc rejects `#[repr(simd)]` structs whose only field is not an array (E0076).
        let prim_type = element.primitive();
        let cbmc_type = if matches!(prim_type, Primitive::Pointer(_)) {
            Type::unsigned_int(self.symbol_table.machine_model().pointer_width)
        } else {
            let rust_type = self.codegen_prim_typ(prim_type);
            self.codegen_ty(rust_type)
        };

        Type::vector(cbmc_type, size)
    }

    /// the function type of the current instance
    pub fn fn_typ(&mut self, instance: InstanceStable, body: &Body) -> Type {
        if self.is_unsupported_variadic(instance) {
            // Asking for the ABI of such a function aborts compilation (c.f.
            // `is_unsupported_variadic`), so derive the declaration from the signature.
            // `codegen_function` leaves it a declaration: Kani cannot model the body, and calls to
            // it are replaced by an unsupported-construct stub.
            let sig = instance.ty().kind().fn_sig().unwrap().value;
            return self.codegen_function_sig_stable(sig);
        }
        let fn_abi = self.fn_abi_stable(instance);
        let params: Vec<Parameter> = self
            .codegen_args(instance, &fn_abi)
            .filter_map(|(i, arg_abi)| {
                let ty = arg_abi.ty;
                debug!(?i, ?arg_abi, "fn_typ");
                if arg_abi.mode == PassMode::Ignore {
                    // We ignore zero-sized parameters.
                    // See https://github.com/model-checking/kani/issues/274 for more details.
                    None
                } else {
                    // An arg is the local with index offset by one (return value is always local 0)
                    let lc = i + 1;
                    let mut ident = self.codegen_var_name(&lc);

                    // `spread_arg` indicates that the last argument is tupled
                    // at the LLVM/codegen level, so we need to declare the individual
                    // components as parameters with a special naming convention
                    // so that we can "retuple" them in the function prelude.
                    // See: compiler/rustc_codegen_llvm/src/gotoc/mod.rs:codegen_function_prelude
                    if let Some(spread) = body.spread_arg()
                        && lc >= spread
                    {
                        let (name, _) = self.codegen_spread_arg_name(&lc);
                        ident = name;
                    }
                    // Unsized-by-value arguments (`unsized_fn_params`, e.g. `fn f(self: [T])`)
                    // cannot be a parameter of their (incomplete) unsized type, and the length /
                    // vtable metadata must be carried somewhere, so represent them as fat pointers.
                    // `codegen_local` / `codegen_place_stable` recover the pointee accordingly.
                    let param_ty = if self.is_unsized(rustc_internal::internal(self.tcx, ty)) {
                        self.codegen_ty_ref_stable(ty)
                    } else {
                        self.codegen_ty_stable(ty)
                    };
                    Some(param_ty.as_parameter(Some(ident.clone().into()), Some(ident.into())))
                }
            })
            .collect();

        debug!(?params, ?fn_abi, "function_type");
        let ret_type = self.codegen_ty_stable(fn_abi.ret.ty);
        if fn_abi.c_variadic {
            Type::variadic_code(params, ret_type)
        } else {
            Type::code(params, ret_type)
        }
    }

    /// Generate code for a valid object-safe trait receiver type.
    ///
    /// Note that all these types only contain the data pointer and ZST fields. Thus, we generate
    /// the non-ZST branch manually. In some cases, this method is called from inside
    /// `codegen_ty(arg_ty)` so we don't have information about the final type.
    fn codegen_trait_receiver(&mut self, arg_ty: Ty<'tcx>) -> Type {
        // Collect structs that need to be modified
        // Collect the non-ZST fields until we find a fat pointer.
        let mut data_path = vec![arg_ty];
        data_path.extend(self.receiver_data_path(arg_ty).map(|(_, typ)| typ));

        trace!(?arg_ty, ?data_path, "codegen_trait_receiver");
        let orig_pointer_ty = data_path.pop().unwrap();
        assert!(self.is_vtable_fat_pointer(orig_pointer_ty));

        // Traverse type and replace pointer type.
        let ptr_type = self.codegen_trait_data_pointer(pointee_type(orig_pointer_ty).unwrap());
        data_path.iter().rev().fold(ptr_type, |last_type, curr| {
            // Codegen the type replacing the non-zst field.
            let new_name = self.ty_mangled_name(*curr).to_string() + "::WithDataPtr";
            let new_pretty_name = format!("{}::WithDataPtr", self.ty_pretty_name(*curr));
            if let ty::Adt(adt_def, adt_args) = curr.kind() {
                let variant = adt_def.variants().get(VariantIdx::from_u32(0)).unwrap();
                let fields = &variant.fields;
                self.ensure_struct(new_name, new_pretty_name, |ctx, s_name| {
                    let fields_shape = ctx.layout_of(*curr).layout.fields();
                    let components = fields_shape
                        .index_by_increasing_offset()
                        .map(|idx| {
                            let fidx = FieldIdx::from(idx);
                            let name = field_name(variant, fidx).intern();
                            let field_ty = fields[fidx].ty(ctx.tcx, adt_args).skip_normalization();
                            let typ = if !ctx.is_zst(field_ty) {
                                last_type.clone()
                            } else {
                                ctx.codegen_ty(field_ty)
                            };
                            DatatypeComponent::Field { name, typ }
                        })
                        .collect();
                    trace!(?data_path, ?curr, ?s_name, ?components, "codegen_trait_receiver");
                    components
                })
            } else if matches!(curr.kind(), ty::Pat(..)) {
                // A pattern type is codegen'd as a struct with a single tuple-like field holding
                // the type it constrains, so rebuild it with the thin data pointer in that field.
                self.ensure_struct(new_name, new_pretty_name, |_, _| {
                    vec![DatatypeComponent::Field {
                        name: GotocCtx::tuple_fld_name(0).intern(),
                        typ: last_type.clone(),
                    }]
                })
            } else {
                unreachable!("Expected structs only {:?}", curr);
            }
        })
    }
}

/// Use maps instead of lists to manage mir struct components.
impl<'tcx, 'r> GotocCtx<'tcx, 'r> {
    /// Extract a trait type from a `Struct<dyn T>`.
    /// Note that `T` must be the last element of the struct.
    /// This also handles nested cases: `Struct<Struct<dyn T>>` returns `dyn T`
    pub fn extract_trait_type(&self, struct_type: Ty<'tcx>) -> Option<Ty<'tcx>> {
        if !self.use_vtable_fat_pointer(struct_type) {
            warn!(got=?struct_type, "Expected trait type or a DST struct with a trait element.");
            return None;
        }

        let ty = rustc_internal::stable(struct_type);
        rustc_internal::internal(
            self.tcx,
            crate::kani_middle::abi::LayoutOf::new(ty).unsized_tail(),
        )
    }

    /// This function provides an iterator that traverses the data path of a receiver type. I.e.:
    /// the path that leads to the data pointer.
    ///
    /// E.g.: For `Rc<dyn T>` where the Rc definition is:
    /// ```
    /// pub struct Rc<T: ?Sized> {
    ///    ptr: NonNull<RcBox<T>>,
    ///    phantom: PhantomData<RcBox<T>>,
    /// }
    ///
    /// pub struct NonNull<T: ?Sized> {
    ///    pointer: *const T,
    /// }
    /// ```
    ///
    /// The behavior will be:
    /// ```text
    /// let it = self.receiver_data_path(rc_typ);
    /// assert_eq!(it.next(), Some((String::from("ptr"), non_null_typ);
    /// assert_eq!(it.next(), Some((String::from("pointer"), raw_ptr_typ);
    /// assert_eq!(it.next(), None);
    /// ```
    ///
    /// Pre-condition: The argument must be a valid receiver for dispatchable trait functions.
    /// See <https://doc.rust-lang.org/reference/items/traits.html#object-safety> for more details.
    pub fn receiver_data_path<'a>(
        &'a self,
        typ: Ty<'tcx>,
    ) -> impl Iterator<Item = (String, Ty<'tcx>)> + 'a {
        struct ReceiverIter<'tcx, 'a, 'r> {
            pub curr: Ty<'tcx>,
            pub ctx: &'a GotocCtx<'tcx, 'r>,
        }

        impl<'tcx> Iterator for ReceiverIter<'tcx, '_, '_> {
            type Item = (String, Ty<'tcx>);

            fn next(&mut self) -> Option<Self::Item> {
                if let ty::Adt(adt_def, adt_args) = self.curr.kind() {
                    assert_eq!(
                        adt_def.variants().len(),
                        1,
                        "Expected a single-variant ADT. Found {:?}",
                        self.curr
                    );
                    let ctx = self.ctx;
                    let variant = adt_def.variants().get(VariantIdx::from_u32(0)).unwrap();
                    let mut non_zsts = variant
                        .fields
                        .iter_enumerated()
                        .filter(|(_, field)| {
                            !ctx.is_zst(field.ty(ctx.tcx, adt_args).skip_normalization())
                        })
                        .map(|(idx, non_zst)| {
                            (
                                field_name(variant, idx),
                                non_zst.ty(ctx.tcx, adt_args).skip_normalization(),
                            )
                        });
                    let (name, next) = non_zsts.next().expect("Expected one non-zst field.");
                    self.curr = next;
                    assert!(non_zsts.next().is_none(), "Expected only one non-zst field.");
                    Some((name, self.curr))
                } else if let ty::Pat(base_ty, _) = self.curr.kind() {
                    // A pattern type is codegen'd as a struct with a single tuple-like field
                    // holding the type it constrains. `NonNull` holds a
                    // `pattern_type!(*const T is !null)`, so keep walking to reach the pointer.
                    self.curr = base_ty;
                    Some((GotocCtx::tuple_fld_name(0), self.curr))
                } else {
                    None
                }
            }
        }

        ReceiverIter { ctx: self, curr: typ }
    }

    /// Allow us to retrieve the instance arguments in a consistent way.
    /// There are two corner cases that we currently handle:
    /// 1. In some cases, an argument can be ignored (e.g.: ZST arguments in regular Rust calls).
    /// 2. We currently don't support `track_caller`, so we ignore the extra argument that is added to support that.
    ///    Tracked here: <https://github.com/model-checking/kani/issues/374>
    pub fn codegen_args<'a>(
        &self,
        instance: InstanceStable,
        fn_abi: &'a FnAbi,
    ) -> impl Iterator<Item = (usize, &'a ArgAbi)> + use<'a> {
        let requires_caller_location = self.requires_caller_location(instance);
        let num_args = fn_abi.args.len();
        fn_abi.args.iter().enumerate().filter(move |(idx, arg_abi)| {
            arg_abi.mode != PassMode::Ignore && !(requires_caller_location && idx + 1 == num_args)
        })
    }
}

/// Return the datatype components for fields are present in every vtable struct.
///
/// We follow the order from the `TyCtxt::::COMMON_VTABLE_ENTRIES`.
fn common_vtable_fields(drop_in_place: Type) -> Vec<DatatypeComponent> {
    let fields: Vec<DatatypeComponent> = TyCtxt::COMMON_VTABLE_ENTRIES
        .iter()
        .map(|entry| match entry {
            VtblEntry::MetadataDropInPlace => {
                DatatypeComponent::field(VTABLE_DROP_FIELD, drop_in_place.clone())
            }
            VtblEntry::MetadataSize => DatatypeComponent::field(VTABLE_SIZE_FIELD, Type::size_t()),
            VtblEntry::MetadataAlign => {
                DatatypeComponent::field(VTABLE_ALIGN_FIELD, Type::size_t())
            }
            VtblEntry::Vacant | VtblEntry::Method(_) | VtblEntry::TraitVPtr(_) => {
                unimplemented!("Entry shouldn't be common: {:?}", entry)
            }
        })
        .collect();
    assert_eq!(fields.len(), 3, "We expect only three common fields for every vtable.");
    fields
}

/// If given type is a Ref / Raw ref, return the pointee type.
pub fn pointee_type(mir_type: Ty) -> Option<Ty> {
    match mir_type.kind() {
        ty::Ref(_, pointee_type, _) => Some(pointee_type),
        ty::RawPtr(pointee_type, _) => Some(pointee_type),
        _ => None,
    }
}

/// Extracts the pointee type if the given mir type is either a known smart pointer (Box, Rc, ..)
/// or a regular pointer.
pub fn std_pointee_type(mir_type: Ty) -> Option<Ty> {
    mir_type.builtin_deref(true)
}

impl<'tcx, 'r> GotocCtx<'tcx, 'r> {
    /// Resolve a type projection met while computing pointer metadata, e.g. the tail of a struct
    /// whose last field is an associated type (`struct Wrap<S: Storage> { _b: S::Buffer }`).
    /// Leaving it unresolved classifies such a reference as a thin pointer, and the unsized cast
    /// then tries to build a slice fat pointer out of it, c.f.
    /// <https://github.com/model-checking/kani/issues/4812>.
    ///
    /// This instantiates the current instance's arguments *and* normalizes, as
    /// [`Self::monomorphize`] and therefore [`Self::is_unsized`] do. Normalizing alone would leave
    /// the two halves of the thin/fat decision disagreeing about a type that still carries generic
    /// parameters -- `is_unsized` resolving it, the metadata computation not -- which is #4812's
    /// shape again: unsized, metadata unavailable, thin pointer.
    ///
    /// Falling back to the unresolved type keeps `ptr_metadata_ty_or_tail` returning the tail as
    /// `Err` rather than panicking. Note that `ptr_metadata_ty` `bug!`s on that `Err` instead, so
    /// the fallback only ever helps `use_thin_pointer`.
    fn resolve_metadata_ty(&self, unnormalized: Unnormalized<'tcx, Ty<'tcx>>) -> Ty<'tcx> {
        let ty = unnormalized.skip_normalization();
        let typing_env = ty::TypingEnv::fully_monomorphized();
        if let Some(current_fn) = &self.current_fn
            && let Ok(resolved) =
                current_fn.instance().try_instantiate_mir_and_normalize_erasing_regions(
                    self.tcx,
                    typing_env,
                    ty::EarlyBinder::bind(self.tcx, ty),
                )
        {
            return resolved;
        }
        self.tcx.try_normalize_erasing_regions(typing_env, unnormalized).unwrap_or(ty)
    }

    /// A pointer to the mir type should be a thin pointer.
    /// Use thin pointer if the type is sized or if the resulting pointer has no metadata.
    /// Note: Foreign items are unsized but it codegen as a thin pointer since there is no
    /// metadata associated with it.
    pub fn use_thin_pointer(&self, mir_type: Ty<'tcx>) -> bool {
        // ptr_metadata_ty is not defined on all types, the projection of an associated type
        let metadata =
            mir_type.ptr_metadata_ty_or_tail(self.tcx, |ty| self.resolve_metadata_ty(ty));
        !self.is_unsized(mir_type)
            || metadata.is_err()
            || (metadata.unwrap() == self.tcx.types.unit)
    }

    /// We use fat pointer if not thin pointer.
    pub fn use_fat_pointer(&self, mir_type: Ty<'tcx>) -> bool {
        !self.use_thin_pointer(mir_type)
    }

    /// A pointer to the mir type should be a slice fat pointer.
    /// We use a slice fat pointer if the metadata is the slice length (type usize).
    pub fn use_slice_fat_pointer(&self, mir_type: Ty<'tcx>) -> bool {
        let metadata = mir_type.ptr_metadata_ty(self.tcx, |ty| self.resolve_metadata_ty(ty));
        metadata == self.tcx.types.usize
    }
    /// A pointer to the mir type should be a vtable fat pointer.
    /// We use a vtable fat pointer if this is a fat pointer to anything that is not a slice ptr.
    /// I.e.: The metadata is not length (type usize).
    pub fn use_vtable_fat_pointer(&self, mir_type: Ty<'tcx>) -> bool {
        let metadata = mir_type.ptr_metadata_ty(self.tcx, |ty| self.resolve_metadata_ty(ty));
        metadata != self.tcx.types.unit && metadata != self.tcx.types.usize
    }

    /// Does the current mir represent a fat pointer (Raw pointer or ref)
    /// TODO: Should we use `std_pointee_type` here?
    /// <https://github.com/model-checking/kani/issues/1529>
    pub fn is_fat_pointer(&self, pointer_ty: Ty<'tcx>) -> bool {
        pointee_type(pointer_ty).is_some_and(|pointee_ty| self.use_fat_pointer(pointee_ty))
    }

    /// Check if the mir type already is a vtable fat pointer.
    pub fn is_vtable_fat_pointer(&self, mir_type: Ty<'tcx>) -> bool {
        pointee_type(mir_type).is_some_and(|pointee_ty| self.use_vtable_fat_pointer(pointee_ty))
    }
}

/// Replace the bound regions of every binder in a type by erased regions, and drop the binder,
/// so that types that only differ in their (higher-ranked) regions become equal.
struct EraseBoundRegions<'tcx> {
    tcx: TyCtxt<'tcx>,
}

impl<'tcx> TypeFolder<TyCtxt<'tcx>> for EraseBoundRegions<'tcx> {
    fn cx(&self) -> TyCtxt<'tcx> {
        self.tcx
    }

    fn fold_binder<T: TypeFoldable<TyCtxt<'tcx>>>(
        &mut self,
        t: ty::Binder<'tcx, T>,
    ) -> ty::Binder<'tcx, T> {
        // Only regions can be erased: keep a binder of types or constants as is.
        if t.bound_vars().iter().any(|var| !matches!(var, ty::BoundVariableKind::Region(_))) {
            return t.super_fold_with(self);
        }
        ty::Binder::dummy(self.tcx.instantiate_bound_regions_with_erased(t).fold_with(self))
    }
}
