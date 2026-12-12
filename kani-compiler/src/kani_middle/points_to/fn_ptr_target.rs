// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Find the target of a call through a function pointer when the calling body alone proves it.
//!
//! The memory initialization checks follow such a call only when the function pointer has a
//! single possible value: a constant pointing to a function, or a local whose every assignment
//! reifies the same function item or copies such a value, and whose address is never taken. The
//! target must also receive the call arguments as an ordinary Rust function does, so the
//! arguments map one-to-one onto its parameters. Any other call stays unsupported.

use crate::kani_middle::transform::is_adt_constructor;
use rustc_middle::ty::{InstanceKind as InternalInstanceKind, TyCtxt, TypingEnv};
use rustc_public::mir::{
    BasicBlock, CastKind, ConstOperand, Local, LocalDecl, Operand, PointerCoercion, Rvalue,
    StatementKind, TerminatorKind, alloc::GlobalAlloc, mono::Instance,
};
use rustc_public::rustc_internal;
use rustc_public::ty::{Abi, ConstantKind, RigidTy, Span, Ty, TyKind};
use std::cell::RefCell;
use std::collections::HashMap;

/// The proven target of the calls through a function pointer in a body, by the span of the call.
///
/// The span is what identifies a call in both the body before Kani's transformations, which the
/// points-to analysis uses, and the instrumented body. Calls sharing a span have a target only if
/// it is proven for each of them and it is the same.
pub(crate) type FnPtrTargets = HashMap<Span, Option<Instance>>;

/// The proven target of a call through a function pointer of type `func_ty` at `span`. Only a
/// call of that type has a target, also when another call shares its span.
pub(crate) fn fn_ptr_target(targets: &FnPtrTargets, func_ty: Ty, span: Span) -> Option<Instance> {
    if !func_ty.kind().is_fn_ptr() {
        return None;
    }
    targets.get(&span).copied().flatten()
}

/// The proven targets of the calls through a function pointer in a body.
pub(crate) fn fn_ptr_call_targets(
    tcx: TyCtxt,
    blocks: &[BasicBlock],
    locals: &[LocalDecl],
    arg_count: usize,
) -> FnPtrTargets {
    let mut targets = FnPtrTargets::new();
    let mut definitions = None;
    for block in blocks {
        let TerminatorKind::Call { func, args, .. } = &block.terminator.kind else { continue };
        let Ok(func_ty) = func.ty(locals) else { continue };
        if !func_ty.kind().is_fn_ptr() {
            continue;
        }
        let definitions = definitions
            .get_or_insert_with(|| LocalDefinitions::new(blocks, locals.len(), arg_count));
        let target = definitions
            .operand_target(func)
            .filter(|target| receives_plain_arguments(tcx, *target, func_ty, args.len()));
        targets
            .entry(block.terminator.source_info.span)
            .and_modify(|known| {
                if *known != target {
                    *known = None;
                }
            })
            .or_insert(target);
    }
    targets
}

/// The assignments to each local of a body, or `None` for a local that may get its value in any
/// other way: the return place and the arguments, a local written in part or by a call, and a
/// local whose address is taken.
struct LocalDefinitions<'a> {
    definitions: Vec<Option<Vec<&'a Rvalue>>>,
    /// The target of each local, once resolved.
    targets: RefCell<Vec<Resolution>>,
}

#[derive(Clone, Copy)]
enum Resolution {
    Pending,
    /// The local's target is being resolved: reaching it again means a cycle of copies.
    InProgress,
    Done(Option<Instance>),
}

impl<'a> LocalDefinitions<'a> {
    fn new(blocks: &'a [BasicBlock], local_count: usize, arg_count: usize) -> Self {
        let mut definitions: Vec<_> =
            (0..local_count).map(|local| (local > arg_count).then(Vec::new)).collect();
        let mut unknown = |local: Local| definitions[local] = None;
        let mut plain = Vec::new();
        for block in blocks {
            for statement in &block.statements {
                match &statement.kind {
                    StatementKind::Assign(place, rvalue) => {
                        if place.projection.is_empty() {
                            plain.push((place.local, rvalue));
                        } else {
                            unknown(place.local);
                        }
                        if let Rvalue::Ref(_, _, borrowed) | Rvalue::AddressOf(_, borrowed) = rvalue
                        {
                            unknown(borrowed.local);
                        }
                    }
                    StatementKind::SetDiscriminant { place, .. } => unknown(place.local),
                    StatementKind::FakeRead(..)
                    | StatementKind::StorageLive(..)
                    | StatementKind::StorageDead(..)
                    | StatementKind::PlaceMention(..)
                    | StatementKind::AscribeUserType { .. }
                    | StatementKind::Coverage(..)
                    | StatementKind::Intrinsic(..)
                    | StatementKind::ConstEvalCounter
                    | StatementKind::Nop => {}
                }
            }
            match &block.terminator.kind {
                TerminatorKind::Call { args, destination, .. } => {
                    unknown(destination.local);
                    // The callee may reuse the memory of an argument that is moved into it.
                    for arg in args {
                        if let Operand::Move(place) = arg {
                            unknown(place.local);
                        }
                    }
                }
                TerminatorKind::Drop { place, .. } => unknown(place.local),
                TerminatorKind::InlineAsm { operands, .. } => {
                    for place in operands.iter().filter_map(|operand| operand.out_place.as_ref()) {
                        unknown(place.local);
                    }
                }
                TerminatorKind::Goto { .. }
                | TerminatorKind::SwitchInt { .. }
                | TerminatorKind::Resume
                | TerminatorKind::Abort
                | TerminatorKind::Return
                | TerminatorKind::Unreachable
                | TerminatorKind::Assert { .. } => {}
            }
        }
        for (local, rvalue) in plain {
            if let Some(assignments) = &mut definitions[local] {
                assignments.push(rvalue);
            }
        }
        let targets = RefCell::new(vec![Resolution::Pending; local_count]);
        LocalDefinitions { definitions, targets }
    }

    /// The function that `operand` points to.
    fn operand_target(&self, operand: &Operand) -> Option<Instance> {
        match operand {
            Operand::Constant(constant) => constant_target(constant),
            Operand::Copy(place) | Operand::Move(place) if place.projection.is_empty() => {
                self.local_target(place.local)
            }
            Operand::Copy(_) | Operand::Move(_) | Operand::RuntimeChecks(_) => None,
        }
    }

    /// The function that every assignment to `local` points it to. A use of a local in MIR reads
    /// a value that one of its assignments wrote.
    ///
    /// A local that copies itself through other locals has no target, and neither has any local
    /// copied from it, so the result does not depend on where the resolution started.
    fn local_target(&self, local: Local) -> Option<Instance> {
        match self.targets.borrow()[local] {
            Resolution::Done(target) => return target,
            Resolution::InProgress => return None,
            Resolution::Pending => {}
        }
        self.targets.borrow_mut()[local] = Resolution::InProgress;
        let target = self.definitions[local].as_ref().and_then(|assignments| {
            let mut targets = assignments.iter().map(|rvalue| self.rvalue_target(rvalue));
            let first = targets.next()??;
            targets.all(|target| target == Some(first)).then_some(first)
        });
        self.targets.borrow_mut()[local] = Resolution::Done(target);
        target
    }

    fn rvalue_target(&self, rvalue: &Rvalue) -> Option<Instance> {
        match rvalue {
            Rvalue::Use(operand, _) => self.operand_target(operand),
            Rvalue::Cast(
                CastKind::PointerCoercion(PointerCoercion::ReifyFnPointer(_)),
                Operand::Constant(item),
                _,
            ) => reified_target(item.ty()),
            _ => None,
        }
    }
}

/// The function a constant function pointer points to: its provenance is the function and its
/// offset is zero. This is the function that codegen calls (see `codegen_alloc_pointer`).
fn constant_target(constant: &ConstOperand) -> Option<Instance> {
    let ConstantKind::Allocated(allocation) = constant.const_.kind() else { return None };
    let [(0, provenance)] = allocation.provenance.ptrs.as_slice() else { return None };
    if !allocation.bytes.iter().all(|byte| *byte == Some(0)) {
        return None;
    }
    match GlobalAlloc::from(provenance.0) {
        GlobalAlloc::Function(instance) => Some(instance),
        _ => None,
    }
}

/// The function a function item reifies to, if reachability and codegen agree on it.
fn reified_target(item_ty: Ty) -> Option<Instance> {
    let TyKind::RigidTy(RigidTy::FnDef(def, args)) = item_ty.kind() else { return None };
    let target = Instance::resolve(def, &args).ok()?;
    (Instance::resolve_for_fn_ptr(def, &args).ok()? == target).then_some(target)
}

/// Whether `target` takes `arg_count` arguments through a pointer of type `fn_ptr_ty` as an
/// ordinary Rust function: one parameter per argument, of the same type, and the same return
/// type. A closure or a shim may untuple its arguments (`spread_arg`) or take a receiver first.
fn receives_plain_arguments(
    tcx: TyCtxt,
    target: Instance,
    fn_ptr_ty: Ty,
    arg_count: usize,
) -> bool {
    let internal = rustc_internal::internal(tcx, target);
    let InternalInstanceKind::Item(def_id) = internal.def else { return false };
    if target.is_foreign_item()
        || tcx.is_closure_like(def_id)
        || !(target.has_body() || is_adt_constructor(tcx, def_id))
    {
        return false;
    }
    // The MIR that `instance_body` converts, without converting it.
    let mir = tcx.instance_mir(internal.def);
    if mir.spread_arg.is_some() || mir.arg_count != arg_count {
        return false;
    }
    let env = TypingEnv::fully_monomorphized();
    let fn_ptr_sig = rustc_internal::internal(tcx, fn_ptr_ty).fn_sig(tcx);
    let fn_ptr_sig =
        rustc_internal::stable(tcx.normalize_erasing_late_bound_regions(env, fn_ptr_sig));
    let target_sig = internal.ty(tcx, env).fn_sig(tcx);
    let target_sig =
        rustc_internal::stable(tcx.normalize_erasing_late_bound_regions(env, target_sig));
    fn_ptr_sig.abi == Abi::Rust
        && target_sig.abi == Abi::Rust
        && !fn_ptr_sig.c_variadic
        && !target_sig.c_variadic
        && fn_ptr_sig.inputs_and_output == target_sig.inputs_and_output
}
