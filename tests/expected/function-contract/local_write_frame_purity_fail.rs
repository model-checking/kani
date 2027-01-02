// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts
//! Soundness tests for empty-`modifies` frame-purity analysis: every harness below violates its
//! empty `modifies` frame in a different way and MUST fail verification (i.e. DFCC must not be
//! elided).

#![allow(static_mut_refs)]

extern crate kani;

static mut GLOBAL: u32 = 0;

/// Direct write to a caller-provided `&mut` parameter with no `#[kani::modifies]`.
#[kani::ensures(|_| true)]
fn illegal_param_write(p: &mut u32) {
    *p = 1;
}

#[kani::proof_for_contract(illegal_param_write)]
#[kani::should_panic]
fn check_illegal_param_write() {
    let mut x = 0;
    illegal_param_write(&mut x);
}

/// Direct write to a `static mut` with no `#[kani::modifies]`.
#[kani::ensures(|_| true)]
fn illegal_static_write() {
    unsafe {
        GLOBAL = 1;
    }
}

#[kani::proof_for_contract(illegal_static_write)]
#[kani::should_panic]
fn check_illegal_static_write() {
    unsafe {
        GLOBAL = 0;
    }
    illegal_static_write();
}

/// Double-dereference escape: a stack-local struct stores a pointer to a caller parameter and is
/// passed by `&mut` to a helper that writes through the stored pointer.
struct PtrWrap {
    p: *mut u32,
}

fn write_via_wrap(w: &mut PtrWrap) {
    unsafe {
        *w.p = 42;
    }
}

#[kani::ensures(|_| true)]
fn illegal_double_deref_write(p: &mut u32) {
    let mut w = PtrWrap { p: p as *mut u32 };
    write_via_wrap(&mut w);
}

#[kani::proof_for_contract(illegal_double_deref_write)]
#[kani::should_panic]
fn check_illegal_double_deref_write() {
    let mut x = 0;
    illegal_double_deref_write(&mut x);
}

/// `Drop` escape: a stack-local struct's `Drop` writes through a stored `static mut` pointer.
struct StaticDropWrap {
    p: *mut u32,
}

impl Drop for StaticDropWrap {
    fn drop(&mut self) {
        unsafe {
            *self.p = 99;
        }
    }
}

#[kani::ensures(|_| true)]
fn illegal_drop_static_write() {
    let _w = StaticDropWrap { p: unsafe { &mut GLOBAL as *mut u32 } };
}

#[kani::proof_for_contract(illegal_drop_static_write)]
#[kani::should_panic]
fn check_illegal_drop_static_write() {
    unsafe {
        GLOBAL = 0;
    }
    illegal_drop_static_write();
}

/// Clause write escape: an `ensures` clause writes to a `static mut`.
fn write_global_in_ensures() -> bool {
    unsafe {
        GLOBAL = 7;
    }
    true
}

#[kani::ensures(|_| write_global_in_ensures())]
fn illegal_clause_write() {}

#[kani::proof_for_contract(illegal_clause_write)]
#[kani::should_panic]
fn check_illegal_clause_write() {
    unsafe {
        GLOBAL = 0;
    }
    illegal_clause_write();
}
