// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
//
//! Check that a raw pointer is aligned where the program reads or writes memory through it.
//!
//! Reading or writing a place behind a raw pointer that is not aligned for the pointer's pointee
//! type is undefined behavior, even when only a field of the pointee is accessed and even when the
//! pointee is zero-sized (<https://doc.rust-lang.org/reference/behavior-considered-undefined.html>:
//! "a place is based on a misaligned pointer if the last `*` projection during place computation
//! was performed on a pointer that was not aligned for its type"). CBMC checks that such an access
//! is in bounds of a live object, but not its alignment.
//!
//! rustc checks the alignment of these accesses only when UB checks are on (its `CheckAlignment`
//! pass; `-Z ub-checks`, which debug assertions turn on), so they were unchecked in the standard
//! library, where `ptr::read` and `ptr::write` are a plain read and write of `*src` and `*dst`, and
//! in crates built without UB checks, such as a crate built without debug assertions or any crate
//! under `--prove-safety-only`. This pass checks them in every function that Kani verifies.
//!
//! rustc's pass stays on. It runs before rustc's MIR optimizations, which delete a read whose value
//! is unused and a read or write of a zero-sized value, while this pass sees the MIR after them.
//! With UB checks on, rustc's check still covers those accesses, and an access that both passes see
//! gets both checks. Without UB checks, the deleted accesses are not checked.
//!
//! It checks what rustc's pass checks, with rustc's rule and message, and also:
//! - the instructions that rustc's pass does not visit: terminators (call arguments and
//!   destinations, `switchInt` operands, drops);
//! - discriminant reads and writes that access the tag of an enum;
//! - pointers to slices, `str` and other unsized types: the place must be aligned for the static
//!   alignment of the pointee type (the element's for a slice, a lower bound for a type with a
//!   `dyn` tail).
//!
//! A borrow `&(*ptr).field` creates a reference that must be aligned for the field's type, as rustc
//! checks. A raw borrow `&raw const *ptr` requires nothing, and the code generation checks a
//! borrow `&*ptr` of the whole pointee, so neither is checked here.
//!
//! The pass runs before the other instrumentation passes, so that it checks the places of the
//! program but not the instrumentation's own reads, and so that its checks come first.

use crate::kani_middle::kani_functions::KaniFunction;
use crate::kani_middle::transform::body::{
    CheckType, InsertPosition, MutableBody, SourceInstruction,
};
use crate::kani_middle::transform::check_values::is_instrumentation_model;
use crate::kani_middle::transform::{TransformPass, TransformationType};
use crate::kani_queries::QueryDb;
use rustc_middle::ty::TyCtxt;
use rustc_public::CrateDef;
use rustc_public::CrateNum;
use rustc_public::abi::{TagEncoding, VariantsShape};
use rustc_public::mir::mono::Instance;
use rustc_public::mir::{
    BinOp, Body, CastKind, CopyNonOverlapping, LocalDecl, Mutability, NonDivergingIntrinsic,
    Operand, Place, ProjectionElem, Rvalue, Statement, StatementKind, Terminator, TerminatorKind,
};
use rustc_public::ty::{RigidTy, Ty, TyKind, UintTy, VariantIdx};
use tracing::trace;

/// rustc's message for the same check, as Kani reports it for rustc's `CheckAlignment`.
const MSG: &str =
    "misaligned pointer dereference: address must be a multiple of its type's alignment";

/// Insert an alignment check before each access to a place behind a raw pointer.
#[derive(Debug, Clone)]
pub struct AlignmentPass {
    check_type: CheckType,
    /// The crate of the Kani library: `kani`, or `core` when Kani verifies the standard library.
    /// Only its functions can be instrumentation models.
    kani_crate: Option<CrateNum>,
}

impl AlignmentPass {
    pub fn new(queries: &QueryDb, check_type: CheckType) -> Self {
        let kani_crate = queries.kani_functions().values().next().map(|def| def.krate().id);
        AlignmentPass { check_type, kani_crate }
    }
}

impl TransformPass for AlignmentPass {
    fn transformation_type() -> TransformationType
    where
        Self: Sized,
    {
        TransformationType::Instrumentation
    }

    fn is_enabled(&self, _query_db: &QueryDb) -> bool
    where
        Self: Sized,
    {
        true
    }

    fn transform(&mut self, _tcx: TyCtxt, body: Body, instance: Instance) -> (bool, Body) {
        trace!(function=?instance.name(), "transform");
        // Kani's own functions and the instrumentation models access memory as Kani designed them
        // to, and their accesses are not the program's. The models are recognized by their path,
        // so only those of the Kani library count: user code whose path looks the same is checked.
        if KaniFunction::try_from(instance).is_ok()
            || (Some(instance.def.krate().id) == self.kani_crate
                && is_instrumentation_model(instance))
        {
            return (false, body);
        }
        let mut body = MutableBody::from(body);
        let mut changed = false;
        // A check splits the block before the instruction that it checks and moves that
        // instruction and the rest of the block to a new block at the end. Visiting each block of
        // the original body from its terminator back to its first statement keeps the instructions
        // that are not visited yet where they are, and never visits the new blocks.
        for bb in 0..body.blocks().len() {
            let num_stmts = body.blocks()[bb].statements.len();
            let checks = terminator_checks(body.locals(), &body.blocks()[bb].terminator);
            changed |= self.insert_checks(&mut body, SourceInstruction::Terminator { bb }, checks);
            for idx in (0..num_stmts).rev() {
                let checks = statement_checks(body.locals(), &body.blocks()[bb].statements[idx]);
                changed |=
                    self.insert_checks(&mut body, SourceInstruction::Statement { idx, bb }, checks);
            }
        }
        (changed, body.into())
    }
}

impl AlignmentPass {
    /// Check, before `source`, that each pointer of `checks` is a multiple of its alignment.
    fn insert_checks(
        &self,
        body: &mut MutableBody,
        mut source: SourceInstruction,
        checks: Vec<(Place, u64)>,
    ) -> bool {
        let changed = !checks.is_empty();
        for (ptr, align) in checks {
            let span = source.span(body.blocks());
            let position = InsertPosition::Before;
            // The address of the pointer, as `ptr.addr()` computes it: a cast to a thin pointer,
            // then a transmute to `usize`, which exposes nothing.
            let thin = body.insert_ptr_cast(
                Operand::Copy(ptr),
                Ty::new_tuple(&[]),
                Mutability::Not,
                &mut source,
                position,
            );
            let addr = body.insert_assignment(
                Rvalue::Cast(CastKind::Transmute, Operand::Move(Place::from(thin)), Ty::usize_ty()),
                &mut source,
                position,
            );
            let mask = body.new_uint_operand((align - 1).into(), UintTy::Usize, span);
            let low_bits = body.insert_binary_op(
                BinOp::BitAnd,
                Operand::Move(Place::from(addr)),
                mask,
                &mut source,
                position,
            );
            let zero = body.new_uint_operand(0, UintTy::Usize, span);
            let aligned = body.insert_binary_op(
                BinOp::Eq,
                Operand::Move(Place::from(low_bits)),
                zero,
                &mut source,
                position,
            );
            body.insert_check(&self.check_type, &mut source, position, Some(aligned), MSG);
        }
        changed
    }
}

/// The checks of the places that a statement accesses.
fn statement_checks(locals: &[LocalDecl], stmt: &Statement) -> Vec<(Place, u64)> {
    let mut checks = Checks { locals, checks: vec![] };
    match &stmt.kind {
        StatementKind::Assign(place, rvalue) => {
            checks.rvalue(rvalue);
            checks.access(place);
        }
        StatementKind::SetDiscriminant { place, variant_index } => {
            checks.set_discriminant(place, *variant_index)
        }
        StatementKind::Intrinsic(NonDivergingIntrinsic::Assume(operand)) => checks.operand(operand),
        StatementKind::Intrinsic(NonDivergingIntrinsic::CopyNonOverlapping(
            CopyNonOverlapping { src, dst, count },
        )) => {
            checks.operand(src);
            checks.operand(dst);
            checks.operand(count);
        }
        // A place mention or a fake read accesses nothing, and the others take no place.
        StatementKind::FakeRead(..)
        | StatementKind::PlaceMention(_)
        | StatementKind::StorageLive(_)
        | StatementKind::StorageDead(_)
        | StatementKind::StorageAlloc(_)
        | StatementKind::AscribeUserType { .. }
        | StatementKind::Coverage(_)
        | StatementKind::ConstEvalCounter
        | StatementKind::Nop => {}
    }
    checks.checks
}

/// The checks of the places that a terminator accesses. The destination of a call is evaluated
/// before the call, so its check goes before the call too.
fn terminator_checks(locals: &[LocalDecl], term: &Terminator) -> Vec<(Place, u64)> {
    let mut checks = Checks { locals, checks: vec![] };
    match &term.kind {
        TerminatorKind::Call { func, args, destination, .. } => {
            checks.operand(func);
            args.iter().for_each(|arg| checks.operand(arg));
            checks.access(destination);
        }
        TerminatorKind::SwitchInt { discr, .. } => checks.operand(discr),
        TerminatorKind::Assert { cond, .. } => checks.operand(cond),
        TerminatorKind::Drop { place, .. } => checks.access(place),
        TerminatorKind::InlineAsm { operands, .. } => {
            for operand in operands {
                if let Some(value) = &operand.in_value {
                    checks.operand(value);
                }
                if let Some(place) = &operand.out_place {
                    checks.access(place);
                }
            }
        }
        TerminatorKind::Return
        | TerminatorKind::Goto { .. }
        | TerminatorKind::Resume
        | TerminatorKind::Abort
        | TerminatorKind::Unreachable => {}
    }
    checks.checks
}

/// The pointers that an instruction's accesses require to be aligned, with their alignment.
struct Checks<'a> {
    locals: &'a [LocalDecl],
    checks: Vec<(Place, u64)>,
}

impl Checks<'_> {
    fn push(&mut self, ptr: Place, align: u64) {
        if align > 1 && !self.checks.contains(&(ptr.clone(), align)) {
            self.checks.push((ptr, align));
        }
    }

    fn rvalue(&mut self, rvalue: &Rvalue) {
        match rvalue {
            Rvalue::Use(operand, _)
            | Rvalue::Repeat(operand, _)
            | Rvalue::Cast(_, operand, _)
            | Rvalue::UnaryOp(_, operand) => self.operand(operand),
            Rvalue::BinaryOp(_, lhs, rhs) | Rvalue::CheckedBinaryOp(_, lhs, rhs) => {
                self.operand(lhs);
                self.operand(rhs);
            }
            Rvalue::Aggregate(_, operands) => operands.iter().for_each(|op| self.operand(op)),
            // A reborrow copies the bits of the place.
            Rvalue::CopyForDeref(place) | Rvalue::Reborrow(_, _, place) => self.access(place),
            Rvalue::Discriminant(place) => self.discriminant(place),
            Rvalue::Ref(_, _, place) => self.borrow(place),
            // A raw borrow creates a pointer without accessing the place, `Len` reads the length
            // from the pointer's metadata or the type, and a thread local is not behind a pointer.
            Rvalue::AddressOf(..) | Rvalue::Len(_) | Rvalue::ThreadLocalRef(_) => {}
        }
    }

    fn operand(&mut self, operand: &Operand) {
        match operand {
            Operand::Copy(place) | Operand::Move(place) => self.access(place),
            Operand::Constant(_) | Operand::RuntimeChecks(_) => {}
        }
    }

    /// A read or write of `place`: each raw pointer that it goes through must be aligned for its
    /// pointee type.
    fn access(&mut self, place: &Place) {
        self.derefs(place, false);
    }

    /// A borrow `&place`. The reference must be aligned for the type of the place, as rustc checks
    /// (the offset of a field that can be borrowed is a multiple of its alignment, so the pointer
    /// can be checked instead). The code generation checks a borrow of the whole pointee.
    fn borrow(&mut self, place: &Place) {
        self.derefs(place, true);
    }

    fn derefs(&mut self, place: &Place, borrow: bool) {
        let mut ty = self.locals[place.local].ty;
        let last_deref = place.projection.iter().rposition(|elem| *elem == ProjectionElem::Deref);
        for (idx, elem) in place.projection.iter().enumerate() {
            if *elem == ProjectionElem::Deref
                && let TyKind::RigidTy(RigidTy::RawPtr(pointee, _)) = ty.kind()
            {
                let ptr =
                    Place { local: place.local, projection: place.projection[..idx].to_vec() };
                if borrow && Some(idx) == last_deref {
                    // The pointers before the last one are read, which is an access.
                    if idx + 1 < place.projection.len()
                        && let Ok(place_ty) = place.ty(self.locals)
                        && let Some(align) = static_align(place_ty)
                    {
                        self.push(ptr, align);
                    }
                } else if let Some(align) = static_align(pointee) {
                    self.push(ptr, align);
                }
            }
            let Ok(next) = elem.ty(ty) else { return };
            ty = next;
        }
    }

    /// A read of the discriminant of `place`, which accesses the place if its layout has a tag.
    fn discriminant(&mut self, place: &Place) {
        if let Some(VariantsShape::Multiple { .. }) = self.variants(place) {
            self.access(place);
        }
    }

    /// A write of the discriminant of `place`, which accesses the place if it writes a tag: a
    /// niche-encoded enum writes nothing for its untagged variant.
    fn set_discriminant(&mut self, place: &Place, variant: VariantIdx) {
        match self.variants(place) {
            Some(VariantsShape::Multiple {
                tag_encoding: TagEncoding::Niche { untagged_variant, .. },
                ..
            }) if untagged_variant == variant => {}
            Some(VariantsShape::Multiple { .. }) => self.access(place),
            Some(VariantsShape::Single { .. } | VariantsShape::Empty) | None => {}
        }
    }

    fn variants(&self, place: &Place) -> Option<VariantsShape> {
        Some(place.ty(self.locals).ok()?.layout().ok()?.shape().variants)
    }
}

/// The alignment of `ty` that is known statically: for a slice, the element's; for a type with a
/// `dyn` tail, that of the rest of the type, which is a lower bound of the dynamic alignment.
fn static_align(ty: Ty) -> Option<u64> {
    Some(ty.layout().ok()?.shape().abi_align)
}
