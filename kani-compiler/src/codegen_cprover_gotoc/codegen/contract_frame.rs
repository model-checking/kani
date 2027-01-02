// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Sound interprocedural frame-purity analysis for `proof_for_contract` harnesses.
//!
//! When a function under `proof_for_contract` has no `#[kani::modifies(...)]` targets (and no
//! shadow-memory writes), attaching an empty CBMC DFCC `FunctionContract` still forces
//! `goto-instrument --dfcc --enforce-contract` to allocate 65,536-entry (`2^16 * 8`-byte)
//! object-ID tables for `allocated`, `deallocated`, and `contract_frees`. Whenever the function
//! writes through a pointer to one of its own stack locals (e.g., passing `&mut local` to a helper
//! method), DFCC records the local via `__CPROVER_contracts_write_set_add_decl` and checks every
//! pointer write via `__CPROVER_contracts_write_set_check_assignment`, indexing into that
//! 65,536-entry array. Because `pointer_object(&local)` is not constant-folded by CBMC's
//! simplifier, CBMC bit-blasts the entire 65,536-entry table (~4.2M SAT clauses per write).
//!
//! This module implements a conservative, sound interprocedural MIR analysis that proves when a
//! contract with an empty `modifies` clause is guaranteed to:
//! 1. Only write to stack-allocated locals owned by the checked function's `modifies` wrapper
//!    frame (never to statics, caller memory, or heap memory), and never deallocate memory or
//!    invoke foreign functions, indirect calls, or inline assembly.
//! 2. Only evaluate read-only, allocation/deallocation-free `requires` and `ensures` clauses in
//!    the outer `check` closure (matching DFCC's `no_alloc_dealloc_in_requires` /
//!    `no_alloc_dealloc_in_ensures_clauses` checks).
//!
//! Whenever any instruction or callee cannot be proven frame-pure, the analysis conservatively
//! returns `false` and falls back to full CBMC DFCC instrumentation.

use crate::codegen_cprover_gotoc::GotocCtx;
use crate::intrinsics::Intrinsic;
use crate::kani_middle::kani_functions::{KaniFunction, KaniHook, KaniIntrinsic, KaniModel};
use crate::kani_middle::{is_anon_static, is_interior_mut};
use rustc_public::CrateDef;
use rustc_public::mir::alloc::GlobalAlloc;
use rustc_public::mir::mono::{Instance, InstanceKind};
use rustc_public::mir::{
    BasicBlockIdx, BinOp, Body, CastKind, Mutability, NonDivergingIntrinsic, Operand, Place,
    PointerCoercion, ProjectionElem, Rvalue, StatementKind, Terminator, TerminatorKind,
    UnwindAction,
};
use rustc_public::rustc_internal;
use rustc_public::ty::{
    Allocation, ClosureKind, ConstantKind, MirConst, RigidTy, TyConstKind, TyKind,
};
use std::collections::{HashMap, HashSet, VecDeque};
use tracing::debug;

/// Whether a MIR local is guaranteed to point strictly into a stack local owned by the checked
/// function's `modifies` wrapper frame on all reaching paths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LocalOrigin {
    /// Not proven to point into the checked frame's own stack locals.
    Unknown,
    /// Proven to point strictly into a stack local owned by the checked frame.
    FrameLocal,
}

impl LocalOrigin {
    fn join(self, other: Self) -> Self {
        if self == Self::FrameLocal && other == Self::FrameLocal {
            Self::FrameLocal
        } else {
            Self::Unknown
        }
    }
}

impl GotocCtx<'_, '_> {
    /// Returns `true` only when static interprocedural MIR analysis proves that enforcing an
    /// empty `assigns` clause on `modifies_instance` (wrapped by `check_instance`) is redundant:
    ///
    /// - Every memory write reachable from `modifies_instance` targets a stack local declared
    ///   inside `modifies_instance` (or a callee's own frame), with no writes to statics, caller
    ///   memory, or heap memory, and no deallocations, foreign calls, indirect calls, inline
    ///   assembly, or recursive re-entry into `modifies_instance`.
    /// - Every `requires` and `ensures` clause in `check_instance` (everything reachable from
    ///   `check_instance` other than `modifies_instance` itself) is read-only and performs no
    ///   allocations, deallocations, foreign calls, indirect calls, or inline assembly.
    pub(super) fn is_empty_contract_frame_pure(
        &mut self,
        check_instance: Instance,
        modifies_instance: Instance,
    ) -> bool {
        // Reject variadic or foreign functions immediately.
        if modifies_instance.is_foreign_item() {
            return false;
        }

        let mut analyzer = FramePurityAnalyzer::new(self, check_instance, modifies_instance);
        let result = analyzer.run();
        debug!(
            check = %check_instance.name(),
            modifies = %modifies_instance.name(),
            frame_pure = result,
            "Empty-contract frame-purity analysis result"
        );
        result
    }
}

struct FramePurityAnalyzer<'a, 'tcx, 'r> {
    ctx: &'a mut GotocCtx<'tcx, 'r>,
    check_instance: Instance,
    modifies_instance: Instance,
    /// Memoized results for `(instance, param_is_frame_local)` -> `Some(ret_origin)` if all
    /// reachable writes stay within frame locals, or `None` if rejected.
    memo: HashMap<(Instance, Vec<bool>), Option<LocalOrigin>>,
    /// Instances currently on the recursion stack (cycles are conservatively rejected).
    in_progress: HashSet<(Instance, Vec<bool>)>,
    /// When analyzing `check_instance`'s clauses (`requires`/`ensures`), forbid even frame-local
    /// heap allocations/deallocations and allow calling `modifies_instance`.
    allow_modifies_call: bool,
}

impl<'a, 'tcx, 'r> FramePurityAnalyzer<'a, 'tcx, 'r> {
    fn new(
        ctx: &'a mut GotocCtx<'tcx, 'r>,
        check_instance: Instance,
        modifies_instance: Instance,
    ) -> Self {
        Self {
            ctx,
            check_instance,
            modifies_instance,
            memo: HashMap::new(),
            in_progress: HashSet::new(),
            allow_modifies_call: false,
        }
    }

    fn run(&mut self) -> bool {
        // 1. Verify `modifies_instance` (starting with no frame-local parameters — all of
        //    `modifies_instance`'s parameters are caller-provided pointers to arguments).
        if !self.modifies_instance.has_body() {
            return false;
        }
        let mod_arg_count = {
            let body = self.ctx.transformer.body_ref(self.ctx.tcx, self.modifies_instance);
            if body.spread_arg().is_some() {
                return false;
            }
            body.arg_locals().len()
        };
        if self.check_function(self.modifies_instance, vec![false; mod_arg_count]).is_none() {
            return false;
        }

        // 2. Verify `check_instance` (the `requires` and `ensures` clauses): no allocations,
        //    no deallocations, no foreign/indirect calls, no inline asm, and no writes outside
        //    locals. Reaching `modifies_instance` is allowed because step 1 already proved it
        //    frame-pure.
        if !self.check_instance.has_body() {
            return false;
        }
        let check_arg_count = {
            let body = self.ctx.transformer.body_ref(self.ctx.tcx, self.check_instance);
            if body.spread_arg().is_some() {
                return false;
            }
            body.arg_locals().len()
        };
        self.allow_modifies_call = true;
        let check_ok =
            self.check_function(self.check_instance, vec![false; check_arg_count]).is_some();
        self.allow_modifies_call = false;
        check_ok
    }

    fn check_function(
        &mut self,
        instance: Instance,
        param_origins: Vec<bool>,
    ) -> Option<LocalOrigin> {
        let key = (instance, param_origins.clone());
        if let Some(&cached) = self.memo.get(&key) {
            return cached;
        }
        if !self.in_progress.insert(key.clone()) {
            // Conservatively reject recursive cycles.
            return None;
        }

        let res = self.analyze_body(instance, &param_origins);

        self.in_progress.remove(&key);
        self.memo.insert(key, res);
        res
    }

    fn analyze_body(&mut self, instance: Instance, param_origins: &[bool]) -> Option<LocalOrigin> {
        let body = self.ctx.transformer.body_ref(self.ctx.tcx, instance).clone();
        let arg_count = body.arg_locals().len();
        if param_origins.len() != arg_count || body.spread_arg().is_some() {
            return None;
        }

        let mut origins = vec![LocalOrigin::Unknown; body.locals().len()];
        // `modifies_instance`'s own parameters are always caller-provided arguments, never
        // frame-local allocations owned by the checked function.
        if instance != self.modifies_instance {
            for (idx, &is_local) in param_origins.iter().enumerate() {
                if is_local {
                    origins[idx + 1] = LocalOrigin::FrameLocal;
                }
            }
        }

        // Forward must-fixpoint over CFG basic blocks: a local is `FrameLocal` at a block entry
        // only if every reachable predecessor agrees it is `FrameLocal`.
        let num_blocks = body.blocks.len();
        let mut entry_origins: Vec<Option<Vec<LocalOrigin>>> = vec![None; num_blocks];
        let mut worklist: VecDeque<BasicBlockIdx> = VecDeque::new();

        if num_blocks > 0 {
            entry_origins[0] = Some(origins.clone());
            worklist.push_back(0);
        }

        while let Some(bb_idx) = worklist.pop_front() {
            let Some(state_in) = entry_origins[bb_idx].clone() else {
                continue;
            };
            let state_out = match self.transfer_block(instance, &body, bb_idx, state_in) {
                Ok(out) => out,
                Err(()) => return None,
            };

            for succ in block_successors(&body.blocks[bb_idx].terminator) {
                match &mut entry_origins[succ] {
                    None => {
                        entry_origins[succ] = Some(state_out.clone());
                        worklist.push_back(succ);
                    }
                    Some(existing) => {
                        let mut changed = false;
                        for (dst, &src) in existing.iter_mut().zip(state_out.iter()) {
                            let joined = dst.join(src);
                            if joined != *dst {
                                *dst = joined;
                                changed = true;
                            }
                        }
                        if changed {
                            worklist.push_back(succ);
                        }
                    }
                }
            }
        }

        // Verify that every reachable block (with its converged must-origins) satisfies all
        // write/call/drop safety checks, and join the return local's origin across all
        // reachable `Return` blocks.
        let mut ret_origin: Option<LocalOrigin> = None;
        for bb_idx in 0..num_blocks {
            if let Some(state_in) = entry_origins[bb_idx].clone() {
                let state_out = match self.verify_block(instance, &body, bb_idx, state_in) {
                    Ok(out) => out,
                    Err(reason) => {
                        debug!(
                            fn_name = %instance.name(),
                            bb = bb_idx,
                            reason,
                            "Rejected in verify_block"
                        );
                        return None;
                    }
                };
                if matches!(body.blocks[bb_idx].terminator.kind, TerminatorKind::Return) {
                    ret_origin = Some(match ret_origin {
                        None => state_out[0],
                        Some(prev) => prev.join(state_out[0]),
                    });
                }
            }
        }

        Some(ret_origin.unwrap_or(LocalOrigin::Unknown))
    }

    /// Propagate `LocalOrigin` across one basic block without yet failing on writes.
    fn transfer_block(
        &self,
        instance: Instance,
        body: &Body,
        bb_idx: BasicBlockIdx,
        mut state: Vec<LocalOrigin>,
    ) -> Result<Vec<LocalOrigin>, ()> {
        let block = &body.blocks[bb_idx];
        for stmt in &block.statements {
            if let StatementKind::Assign(lhs, rhs) = &stmt.kind {
                let rhs_origin = self.eval_rvalue(instance, body, &state, rhs);
                set_place_origin(body, &mut state, lhs, rhs_origin);
            }
        }

        if let TerminatorKind::Call { destination, .. } = &block.terminator.kind {
            // Call return values are conservatively `Unknown` (never assumed to point to a
            // frame local).
            set_place_origin(body, &mut state, destination, LocalOrigin::Unknown);
        }

        Ok(state)
    }

    /// Verify every statement and terminator in `bb_idx` under the converged `state`.
    fn verify_block(
        &mut self,
        instance: Instance,
        body: &Body,
        bb_idx: BasicBlockIdx,
        mut state: Vec<LocalOrigin>,
    ) -> Result<Vec<LocalOrigin>, &'static str> {
        let block = &body.blocks[bb_idx];

        for stmt in &block.statements {
            match &stmt.kind {
                StatementKind::Assign(lhs, rhs) => {
                    self.check_place_constants(lhs)?;
                    self.check_rvalue_constants(rhs)?;
                    self.check_write_place(instance, body, &state, lhs)
                        .map_err(|()| "assign non-local deref")?;
                    let rhs_origin = self.eval_rvalue(instance, body, &state, rhs);
                    set_place_origin(body, &mut state, lhs, rhs_origin);
                }
                StatementKind::SetDiscriminant { place, .. } => {
                    self.check_place_constants(place)?;
                    self.check_write_place(instance, body, &state, place)
                        .map_err(|()| "set_discriminant non-local deref")?;
                }
                StatementKind::Intrinsic(NonDivergingIntrinsic::CopyNonOverlapping(copy)) => {
                    self.check_operand_constants(&copy.src)?;
                    self.check_operand_constants(&copy.dst)?;
                    self.check_operand_constants(&copy.count)?;
                    if self.eval_operand(instance, body, &state, &copy.dst)
                        != LocalOrigin::FrameLocal
                    {
                        return Err("copy_nonoverlapping non-local dst");
                    }
                }
                StatementKind::Intrinsic(NonDivergingIntrinsic::Assume(op)) => {
                    self.check_operand_constants(op)?;
                }
                StatementKind::StorageLive(_)
                | StatementKind::StorageDead(_)
                | StatementKind::StorageAlloc(_)
                | StatementKind::Coverage(_)
                | StatementKind::FakeRead(..)
                | StatementKind::AscribeUserType { .. }
                | StatementKind::Nop
                | StatementKind::ConstEvalCounter => {}
                StatementKind::PlaceMention(_) => return Err("place_mention"),
            }
        }

        match &block.terminator.kind {
            TerminatorKind::SwitchInt { discr, .. } => {
                self.check_operand_constants(discr)?;
            }
            TerminatorKind::Goto { .. }
            | TerminatorKind::Return
            | TerminatorKind::Unreachable
            | TerminatorKind::Resume
            | TerminatorKind::Abort => {}
            TerminatorKind::Assert { cond, .. } => {
                self.check_operand_constants(cond)?;
            }
            TerminatorKind::InlineAsm { .. } => return Err("inline_asm"),
            TerminatorKind::Drop { place, .. } => {
                self.check_place_constants(place)?;
                let place_origin = self.place_address_origin(instance, body, &state, place);
                let Ok(place_ty) = place.ty(body.locals()) else {
                    return Err("drop place ty unavailable");
                };
                let drop_instance = Instance::resolve_drop_in_place(place_ty);
                match drop_instance.kind {
                    InstanceKind::Shim if drop_instance.is_empty_shim() => {}
                    _ => {
                        if self.check_callee(drop_instance, &[place_origin]).is_none() {
                            return Err("drop callee rejected");
                        }
                    }
                }
            }
            TerminatorKind::Call { func, args, destination, .. } => {
                self.check_operand_constants(func)?;
                for arg in args {
                    self.check_operand_constants(arg)?;
                }
                self.check_place_constants(destination)?;
                self.check_write_place(instance, body, &state, destination)
                    .map_err(|()| "call dest non-local deref")?;
                let ret_origin = self.check_call(instance, body, &state, func, args)?;
                set_place_origin(body, &mut state, destination, ret_origin);
            }
        }

        Ok(state)
    }

    /// Check that writing to `place` cannot modify anything outside the checked frame's locals.
    ///
    /// Every dereference in `place.projection` (not just the outermost or innermost one) must
    /// dereference a `FrameLocal` pointer; checking every `Deref` prevents a pointer stored inside
    /// a local struct (e.g. `(*s).ext_ptr`) from escaping the frame check.
    /// Reject references to mutable statics (`static mut`), extern statics, thread-local statics,
    /// or statics with interior mutability (`UnsafeCell`). CBMC's DFCC contract enforcement
    /// havocs such statics (`--nondet-static`) before checking the contract, so an empty
    /// `assigns` contract cannot be elided when any reachable body observes them.
    fn check_mir_const(&self, mir_const: &MirConst) -> Result<(), &'static str> {
        match mir_const.kind() {
            ConstantKind::Allocated(alloc) => {
                if self.alloc_has_mutable_static(alloc) {
                    Err("mutable or interior-mutable static")
                } else {
                    Ok(())
                }
            }
            ConstantKind::ZeroSized => Ok(()),
            ConstantKind::Ty(ty_const) => match ty_const.kind() {
                TyConstKind::Value(_, alloc) => {
                    if self.alloc_has_mutable_static(alloc) {
                        Err("mutable or interior-mutable static")
                    } else {
                        Ok(())
                    }
                }
                TyConstKind::ZSTValue(_) => Ok(()),
                TyConstKind::Bound(..) | TyConstKind::Param(..) | TyConstKind::Unevaluated(..) => {
                    Err("unevaluated type constant")
                }
            },
            ConstantKind::Param(..) | ConstantKind::Unevaluated(..) => Err("unevaluated constant"),
        }
    }

    fn alloc_has_mutable_static(&self, alloc: &Allocation) -> bool {
        let mut visited = HashSet::new();
        self.alloc_has_mutable_static_rec(alloc, &mut visited)
    }

    fn alloc_has_mutable_static_rec(
        &self,
        alloc: &Allocation,
        visited: &mut HashSet<rustc_public::DefId>,
    ) -> bool {
        for (_, prov) in &alloc.provenance.ptrs {
            if let GlobalAlloc::Static(static_def) = GlobalAlloc::from(prov.0) {
                let def_id = static_def.def_id();
                if !visited.insert(def_id) {
                    continue;
                }
                if is_anon_static(self.ctx.tcx, def_id) {
                    if let Ok(nested) = static_def.eval_initializer()
                        && self.alloc_has_mutable_static_rec(&nested, visited)
                    {
                        return true;
                    }
                } else {
                    let internal_id = rustc_internal::internal(self.ctx.tcx, def_id);
                    let init = static_def.eval_initializer().ok();
                    let is_mut = self.ctx.tcx.is_mutable_static(internal_id)
                        || init.as_ref().is_none_or(|a| a.mutability != Mutability::Not);
                    let is_foreign = Instance::from(static_def).is_foreign_item();
                    let has_imut = is_interior_mut(self.ctx.tcx, static_def.ty());
                    if is_mut || is_foreign || has_imut {
                        debug!(
                            static_name = %static_def.name(),
                            is_mut,
                            is_foreign,
                            has_imut,
                            "Rejecting mutable/interior-mutable/foreign static"
                        );
                        return true;
                    }
                    if let Some(nested) = init
                        && self.alloc_has_mutable_static_rec(&nested, visited)
                    {
                        return true;
                    }
                }
            }
        }
        false
    }

    fn check_operand_constants(&self, operand: &Operand) -> Result<(), &'static str> {
        match operand {
            Operand::Constant(c) => self.check_mir_const(&c.const_),
            Operand::Copy(place) | Operand::Move(place) => self.check_place_constants(place),
            Operand::RuntimeChecks(_) => Ok(()),
        }
    }

    fn check_place_constants(&self, _place: &Place) -> Result<(), &'static str> {
        Ok(())
    }

    fn check_rvalue_constants(&self, rvalue: &Rvalue) -> Result<(), &'static str> {
        match rvalue {
            Rvalue::ThreadLocalRef(_) => Err("thread-local static"),
            Rvalue::Use(op, _) => self.check_operand_constants(op),
            Rvalue::Repeat(op, _) => self.check_operand_constants(op),
            Rvalue::Cast(_, op, _) | Rvalue::UnaryOp(_, op) => self.check_operand_constants(op),
            Rvalue::BinaryOp(_, lhs, rhs) | Rvalue::CheckedBinaryOp(_, lhs, rhs) => {
                self.check_operand_constants(lhs)?;
                self.check_operand_constants(rhs)
            }
            Rvalue::Aggregate(_, operands) => {
                for op in operands {
                    self.check_operand_constants(op)?;
                }
                Ok(())
            }
            Rvalue::Ref(_, _, _)
            | Rvalue::Len(_)
            | Rvalue::Discriminant(_)
            | Rvalue::AddressOf(_, _)
            | Rvalue::CopyForDeref(_)
            | Rvalue::Reborrow(..) => Ok(()),
        }
    }

    fn check_write_place(
        &self,
        instance: Instance,
        body: &Body,
        state: &[LocalOrigin],
        place: &Place,
    ) -> Result<(), ()> {
        for (idx, elem) in place.projection.iter().enumerate() {
            if matches!(elem, ProjectionElem::Deref) {
                let prefix =
                    Place { local: place.local, projection: place.projection[..idx].to_vec() };
                if self.eval_place(instance, body, state, &prefix) != LocalOrigin::FrameLocal {
                    return Err(());
                }
            }
        }
        // Direct writes to local variables (including parameters when not dereferenced, and
        // return local `_0`) write only to the current call frame's own locals.
        Ok(())
    }

    /// For a place containing at least one `Deref`, returns `FrameLocal` only when it has a
    /// single `Deref` whose base pointer is `FrameLocal`. Multiple dereferences (e.g.
    /// `(*s).ext_ptr`) load a pointer through memory and are conservatively `Unknown`.
    fn single_deref_prefix_origin(
        &self,
        instance: Instance,
        body: &Body,
        state: &[LocalOrigin],
        place: &Place,
    ) -> LocalOrigin {
        let mut derefs = place
            .projection
            .iter()
            .enumerate()
            .filter_map(|(i, p)| matches!(p, ProjectionElem::Deref).then_some(i));
        let Some(first_deref) = derefs.next() else {
            return self.eval_place(instance, body, state, place);
        };
        if derefs.next().is_some() {
            return LocalOrigin::Unknown;
        }
        let prefix =
            Place { local: place.local, projection: place.projection[..first_deref].to_vec() };
        self.eval_place(instance, body, state, &prefix)
    }

    /// Origin of the *value* obtained by reading `place`.
    ///
    /// For a direct local read without dereference, this returns the local's tracked abstract
    /// origin (`state[place.local]`). For any place that dereferences memory, the loaded value is
    /// conservatively `Unknown`.
    fn eval_place(
        &self,
        _instance: Instance,
        _body: &Body,
        state: &[LocalOrigin],
        place: &Place,
    ) -> LocalOrigin {
        if !place.projection.contains(&ProjectionElem::Deref)
            && place.local > 0
            && place.local < state.len()
        {
            return state[place.local];
        }

        // For a place with one or more dereferences (reading `*p`), the value loaded from memory
        // is conservatively `Unknown`.
        LocalOrigin::Unknown
    }

    /// Origin of a pointer formed by taking the address of `place` (`&place` / `&raw mut place`).
    ///
    /// Borrowing a non-parameter local (or a field of one) always points into the current call
    /// frame's stack storage, hence `FrameLocal`.
    fn place_address_origin(
        &self,
        instance: Instance,
        body: &Body,
        state: &[LocalOrigin],
        place: &Place,
    ) -> LocalOrigin {
        let arg_count = body.arg_locals().len();
        if !place.projection.contains(&ProjectionElem::Deref) {
            if place.local == 0 {
                LocalOrigin::Unknown
            } else if place.local <= arg_count {
                if instance == self.modifies_instance {
                    LocalOrigin::Unknown
                } else if state[place.local] == LocalOrigin::FrameLocal {
                    LocalOrigin::FrameLocal
                } else {
                    LocalOrigin::Unknown
                }
            } else {
                // Borrowing or taking the address of a stack local in this frame.
                LocalOrigin::FrameLocal
            }
        } else {
            // Reborrowing `&(*p).field` preserves `FrameLocal` iff `p` is `FrameLocal`
            // and there is no nested dereference (such as `&(*(*s).ext_ptr)`).
            self.single_deref_prefix_origin(instance, body, state, place)
        }
    }

    fn eval_operand(
        &self,
        instance: Instance,
        body: &Body,
        state: &[LocalOrigin],
        operand: &Operand,
    ) -> LocalOrigin {
        match operand {
            Operand::Copy(place) | Operand::Move(place) => {
                self.eval_place(instance, body, state, place)
            }
            Operand::Constant(_) | Operand::RuntimeChecks(_) => LocalOrigin::Unknown,
        }
    }

    fn eval_rvalue(
        &self,
        instance: Instance,
        body: &Body,
        state: &[LocalOrigin],
        rvalue: &Rvalue,
    ) -> LocalOrigin {
        match rvalue {
            Rvalue::Ref(_, _, place) | Rvalue::AddressOf(_, place) => {
                self.place_address_origin(instance, body, state, place)
            }
            Rvalue::Use(op, _) => self.eval_operand(instance, body, state, op),
            Rvalue::Cast(kind, op, _) => match kind {
                CastKind::PtrToPtr
                | CastKind::PointerCoercion(
                    PointerCoercion::MutToConstPointer
                    | PointerCoercion::ArrayToPointer
                    | PointerCoercion::Unsize,
                ) => self.eval_operand(instance, body, state, op),
                _ => LocalOrigin::Unknown,
            },
            Rvalue::BinaryOp(BinOp::Offset, lhs, _) => {
                self.eval_operand(instance, body, state, lhs)
            }
            Rvalue::Repeat(_, _)
            | Rvalue::Len(_)
            | Rvalue::BinaryOp(_, _, _)
            | Rvalue::CheckedBinaryOp(_, _, _)
            | Rvalue::UnaryOp(_, _)
            | Rvalue::Discriminant(_)
            | Rvalue::Aggregate(_, _)
            | Rvalue::ThreadLocalRef(_)
            | Rvalue::CopyForDeref(_)
            | Rvalue::Reborrow(..) => LocalOrigin::Unknown,
        }
    }

    fn check_call(
        &mut self,
        instance: Instance,
        body: &Body,
        state: &[LocalOrigin],
        func: &Operand,
        args: &[Operand],
    ) -> Result<LocalOrigin, &'static str> {
        let Ok(func_ty) = func.ty(body.locals()) else {
            return Err("call func ty unavailable");
        };
        let TyKind::RigidTy(RigidTy::FnDef(def, fn_args)) = func_ty.kind() else {
            // Indirect call through a function pointer or trait object: conservatively reject.
            return Err("indirect call");
        };
        let Ok(callee) = Instance::resolve(def, &fn_args) else {
            return Err("unresolved fn def");
        };

        // When checking `check_instance`'s clauses (`requires`/`ensures`), allow calling the
        // already-verified `modifies_instance` (via direct call or closure shim).
        if self.allow_modifies_call && self.is_modifies_dispatch(callee, body, args) {
            return Ok(LocalOrigin::Unknown);
        }

        // Evaluate argument origins BEFORE descending into the callee.
        let arg_origins: Vec<LocalOrigin> =
            args.iter().map(|arg| self.eval_operand(instance, body, state, arg)).collect();

        match self.check_callee(callee, &arg_origins) {
            Some(ret_origin) => Ok(ret_origin),
            None => {
                debug!(
                    caller = %instance.name(),
                    callee = %callee.name(),
                    callee_kind = ?callee.kind,
                    has_body = callee.has_body(),
                    arg_count = args.len(),
                    "Rejected callee"
                );
                Err("callee rejected")
            }
        }
    }

    /// Recognize calls to `modifies_instance` (directly or via `FnOnce`/`FnMut`/`Fn` closure
    /// shims generated for `check_instance`).
    fn is_modifies_dispatch(&self, callee: Instance, caller_body: &Body, args: &[Operand]) -> bool {
        if callee == self.modifies_instance {
            return true;
        }
        let Some(first_arg) = args.first() else {
            return false;
        };
        let Ok(first_ty) = first_arg.ty(caller_body.locals()) else {
            return false;
        };
        if matches!(callee.kind, InstanceKind::Shim)
            && let TyKind::RigidTy(RigidTy::Closure(def, closure_args)) = first_ty.kind()
        {
            for kind in [ClosureKind::FnOnce, ClosureKind::FnMut, ClosureKind::Fn] {
                if let Ok(closure_inst) = Instance::resolve_closure(def, &closure_args, kind)
                    && closure_inst == self.modifies_instance
                {
                    return true;
                }
            }
        }
        false
    }

    fn check_callee(
        &mut self,
        callee: Instance,
        arg_origins: &[LocalOrigin],
    ) -> Option<LocalOrigin> {
        // Reject any call back to `check_instance` or `modifies_instance` from outside the
        // explicit top-level dispatch in `check_instance` (already handled by
        // `is_modifies_dispatch`).
        if callee == self.check_instance || callee == self.modifies_instance {
            return None;
        }

        // Empty drop/ctor shims are no-ops.
        if matches!(callee.kind, InstanceKind::Shim) && callee.is_empty_shim() {
            return Some(LocalOrigin::Unknown);
        }

        // Foreign items and LLVM intrinsics have no Rust MIR body and may have arbitrary side
        // effects (including `malloc`/`free`).
        if callee.is_foreign_item() || matches!(callee.kind, InstanceKind::LlvmIntrinsic) {
            return None;
        }

        // Virtual calls cannot be statically resolved to a single body here.
        if matches!(callee.kind, InstanceKind::Virtual { .. }) {
            return None;
        }

        // Check Kani hooks/models/intrinsics BEFORE inspecting MIR bodies (hooked functions
        // have dummy `unreachable!` bodies).
        if let Ok(kfn) = KaniFunction::try_from(callee) {
            return is_frame_safe_kani_function(kfn).then_some(LocalOrigin::Unknown);
        }
        if self.ctx.hooks.hook_applies(self.ctx.tcx, callee).is_some() {
            // Any other hooked function not explicitly classified above is conservatively
            // rejected.
            return None;
        }

        // Check Rust core intrinsics.
        if matches!(callee.kind, InstanceKind::Intrinsic) {
            return is_frame_safe_intrinsic(&Intrinsic::from_instance(&callee))
                .then_some(LocalOrigin::Unknown);
        }

        if !callee.has_body() {
            return None;
        }

        let body_arg_count = {
            let body = self.ctx.transformer.body_ref(self.ctx.tcx, callee);
            if body.spread_arg().is_some() {
                return None;
            }
            body.arg_locals().len()
        };

        if arg_origins.len() != body_arg_count {
            return None;
        }

        let param_origins: Vec<bool> =
            arg_origins.iter().map(|&o| o == LocalOrigin::FrameLocal).collect();

        self.check_function(callee, param_origins)
    }
}

fn set_place_origin(body: &Body, state: &mut [LocalOrigin], place: &Place, origin: LocalOrigin) {
    // Only direct assignments to a local (without projections) update the local's origin.
    // Field projections into an aggregate (e.g. `x.0 = ...`) are handled conservatively by
    // `eval_place` (which never treats an aggregate's field as `FrameLocal` unless `x` itself
    // is `FrameLocal`).
    if place.projection.is_empty() && place.local < body.locals().len() {
        state[place.local] = origin;
    }
}

fn push_unwind(unwind: &UnwindAction, succs: &mut Vec<BasicBlockIdx>) {
    if let UnwindAction::Cleanup(bb) = *unwind {
        succs.push(bb);
    }
}

fn block_successors(terminator: &Terminator) -> Vec<BasicBlockIdx> {
    match &terminator.kind {
        TerminatorKind::Goto { target } => vec![*target],
        TerminatorKind::SwitchInt { targets, .. } => {
            let mut succs: Vec<BasicBlockIdx> = targets.branches().map(|(_, bb)| bb).collect();
            succs.push(targets.otherwise());
            succs
        }
        TerminatorKind::Drop { target, unwind, .. }
        | TerminatorKind::Assert { target, unwind, .. } => {
            let mut succs = vec![*target];
            push_unwind(unwind, &mut succs);
            succs
        }
        TerminatorKind::Call { target, unwind, .. } => {
            let mut succs = Vec::new();
            if let Some(target) = target {
                succs.push(*target);
            }
            push_unwind(unwind, &mut succs);
            succs
        }
        TerminatorKind::Return
        | TerminatorKind::Unreachable
        | TerminatorKind::Resume
        | TerminatorKind::Abort
        | TerminatorKind::InlineAsm { .. } => Vec::new(),
    }
}

/// Kani hooks, models, and intrinsics that never write to user memory outside their return value
/// (or write only verifier-internal `__CPROVER_*` / `__VERIFIER_*` contract tracking state).
fn is_frame_safe_kani_function(kfn: KaniFunction) -> bool {
    match kfn {
        KaniFunction::Hook(hook) => matches!(
            hook,
            KaniHook::AnyRaw
                | KaniHook::Assert
                | KaniHook::SliceValidityAssume
                | KaniHook::Assume
                | KaniHook::Check
                | KaniHook::ClauseEffectsCheck
                | KaniHook::ClauseEffectsEnter
                | KaniHook::ClauseEffectsExit
                | KaniHook::ClauseForbid
                | KaniHook::ClauseMarkOwned
                | KaniHook::ClauseWrite
                | KaniHook::ContractAssume
                | KaniHook::Cover
                | KaniHook::FloatToIntInRange
                | KaniHook::InitContracts
                | KaniHook::InternalCover
                | KaniHook::IsAllocated
                | KaniHook::IsEnforcedContractInstance
                | KaniHook::Panic
                | KaniHook::PanicAssert
                | KaniHook::PointerObject
                | KaniHook::PointerOffset
                | KaniHook::SafetyCheck
                | KaniHook::SafetyCheckNoAssume
                | KaniHook::UnsupportedCheck
                | KaniHook::UntrackedDeref
        ),
        KaniFunction::Model(model) => matches!(
            model,
            KaniModel::AlignOfDynObject
                | KaniModel::AlignOfVal
                | KaniModel::Any
                | KaniModel::AnyByteStrRef
                | KaniModel::AnyCStrRef
                | KaniModel::AnyCharArrayRefSearcher
                | KaniModel::AnyCharArraySearcher
                | KaniModel::AnyCharSliceSearcher
                | KaniModel::AnyFormatter
                | KaniModel::AnyPtr
                | KaniModel::AnySliceRef
                | KaniModel::AnySliceRefUnbounded
                | KaniModel::AnyStrRef
                | KaniModel::AnyWtf8Ref
                | KaniModel::AssumeSafe
                | KaniModel::BoundedAny
                | KaniModel::ClauseMarkOwned
                | KaniModel::ClauseWrite
                | KaniModel::ContractCheckMode
                | KaniModel::EndContractCheck
                | KaniModel::EnterContractClause
                | KaniModel::ExitContractClause
                | KaniModel::InContractClause
                | KaniModel::IsPtrInitialized
                | KaniModel::IsSliceChunkPtrInitialized
                | KaniModel::IsSlicePtrInitialized
                | KaniModel::IsStrPtrInitialized
                | KaniModel::IsUntypedWrite
                | KaniModel::NondetFn0
                | KaniModel::NondetFn1
                | KaniModel::NondetFn1Ref
                | KaniModel::NondetFn2
                | KaniModel::NondetFn2RefRef
                | KaniModel::NondetFn2RefVal
                | KaniModel::NondetFn2ValRef
                | KaniModel::NondetFn3
                | KaniModel::Offset
                | KaniModel::PanicStub
                | KaniModel::PtrOffsetFrom
                | KaniModel::PtrOffsetFromUnsigned
                | KaniModel::RestorePanicPermission
                | KaniModel::RunContract
                | KaniModel::RunContractCheck
                | KaniModel::SetPanicsIf
                | KaniModel::SetPanicsOnlyIf
                | KaniModel::SizeOfDynObject
                | KaniModel::SizeOfSliceObject
                | KaniModel::SizeOfVal
        ),
        KaniFunction::Intrinsic(intr) => matches!(
            intr,
            KaniIntrinsic::CheckedAlignOf
                | KaniIntrinsic::CheckedSizeOf
                | KaniIntrinsic::IsInitialized
                | KaniIntrinsic::ValidValue
        ),
    }
}

/// Rust core intrinsics that only read their arguments and write to their destination local.
fn is_frame_safe_intrinsic(intr: &Intrinsic) -> bool {
    matches!(
        intr,
        Intrinsic::AddWithOverflow
            | Intrinsic::AlignOf
            | Intrinsic::AlignOfVal
            | Intrinsic::AssertInhabited
            | Intrinsic::AssertMemUninitializedValid
            | Intrinsic::AssertZeroValid
            | Intrinsic::Assume
            | Intrinsic::Bitreverse
            | Intrinsic::BlackBox
            | Intrinsic::Breakpoint
            | Intrinsic::Bswap
            | Intrinsic::CeilF32
            | Intrinsic::CeilF64
            | Intrinsic::CompareBytes
            | Intrinsic::CopySignF32
            | Intrinsic::CopySignF64
            | Intrinsic::CosF32
            | Intrinsic::CosF64
            | Intrinsic::Ctlz
            | Intrinsic::CtlzNonZero
            | Intrinsic::Ctpop
            | Intrinsic::Cttz
            | Intrinsic::CttzNonZero
            | Intrinsic::DiscriminantValue
            | Intrinsic::ExactDiv
            | Intrinsic::Exp2F32
            | Intrinsic::Exp2F64
            | Intrinsic::ExpF32
            | Intrinsic::ExpF64
            | Intrinsic::FabsF128
            | Intrinsic::FabsF16
            | Intrinsic::FabsF32
            | Intrinsic::FabsF64
            | Intrinsic::FaddFast
            | Intrinsic::FdivFast
            | Intrinsic::FloatToIntUnchecked
            | Intrinsic::FloorF32
            | Intrinsic::FloorF64
            | Intrinsic::FmafF32
            | Intrinsic::FmafF64
            | Intrinsic::FmulFast
            | Intrinsic::Forget
            | Intrinsic::FsubFast
            | Intrinsic::IsValStaticallyKnown
            | Intrinsic::Likely
            | Intrinsic::Log10F32
            | Intrinsic::Log10F64
            | Intrinsic::Log2F32
            | Intrinsic::Log2F64
            | Intrinsic::LogF32
            | Intrinsic::LogF64
            | Intrinsic::MaxNumF32
            | Intrinsic::MaxNumF64
            | Intrinsic::MinNumF32
            | Intrinsic::MinNumF64
            | Intrinsic::MulWithOverflow
            | Intrinsic::PowF32
            | Intrinsic::PowF64
            | Intrinsic::PowIF32
            | Intrinsic::PowIF64
            | Intrinsic::PtrGuaranteedCmp
            | Intrinsic::PtrOffsetFrom
            | Intrinsic::PtrOffsetFromUnsigned
            | Intrinsic::RawEq
            | Intrinsic::RotateLeft
            | Intrinsic::RotateRight
            | Intrinsic::RoundF32
            | Intrinsic::RoundF64
            | Intrinsic::RoundTiesEvenF32
            | Intrinsic::RoundTiesEvenF64
            | Intrinsic::SaturatingAdd
            | Intrinsic::SaturatingSub
            | Intrinsic::SinF32
            | Intrinsic::SinF64
            | Intrinsic::SimdAdd
            | Intrinsic::SimdAnd
            | Intrinsic::SimdDiv
            | Intrinsic::SimdEq
            | Intrinsic::SimdExtract
            | Intrinsic::SimdGe
            | Intrinsic::SimdGt
            | Intrinsic::SimdLe
            | Intrinsic::SimdLt
            | Intrinsic::SimdMul
            | Intrinsic::SimdNe
            | Intrinsic::SimdOr
            | Intrinsic::SimdReduceAll
            | Intrinsic::SimdReduceMax
            | Intrinsic::SimdReduceMin
            | Intrinsic::SimdRem
            | Intrinsic::SimdShl
            | Intrinsic::SimdShr
            | Intrinsic::SimdShuffle(_)
            | Intrinsic::SimdSplat
            | Intrinsic::SimdSub
            | Intrinsic::SimdXor
            | Intrinsic::SizeOf
            | Intrinsic::SizeOfVal
            | Intrinsic::SqrtF32
            | Intrinsic::SqrtF64
            | Intrinsic::SubWithOverflow
            | Intrinsic::TruncF32
            | Intrinsic::TruncF64
            | Intrinsic::UncheckedDiv
            | Intrinsic::UncheckedRem
            | Intrinsic::UnalignedVolatileLoad
            | Intrinsic::Unlikely
            | Intrinsic::VolatileLoad
            | Intrinsic::VtableAlign
            | Intrinsic::VtableSize
            | Intrinsic::WrappingAdd
            | Intrinsic::WrappingMul
            | Intrinsic::WrappingSub
    )
}
