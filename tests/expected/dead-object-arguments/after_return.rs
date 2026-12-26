// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Checks that a pointer to a function's parameter is dangling once the function returns: reads,
//! writes and references through it fail, for parameters of functions, closures, methods and
//! generic functions, and for parameters whose address is taken for a callee or a closure.

#[inline(never)]
fn addr_of_param(v: u32) -> *const u32 {
    &raw const v
}

#[inline(never)]
fn addr_of_mut_param(mut v: u32) -> *mut u32 {
    &raw mut v
}

#[kani::proof]
fn read_after_return() {
    let p = addr_of_param(5);
    let _v = unsafe { *p };
}

#[kani::proof]
fn write_after_return() {
    let p = addr_of_mut_param(5);
    unsafe { *p = 7 };
}

#[kani::proof]
fn reference_after_return() {
    let p = addr_of_param(5);
    let _r: &u32 = unsafe { &*p };
}

#[kani::proof]
fn closure_param_after_return() {
    let addr_of = |v: u32| -> *const u32 { &raw const v };
    let p = addr_of(5);
    let _v = unsafe { *p };
}

struct Holder(u32);

impl Holder {
    #[inline(never)]
    fn addr_of_param(&self, v: u32) -> *const u32 {
        &raw const v
    }

    #[inline(never)]
    fn addr_of_self(self) -> *const Holder {
        &raw const self
    }
}

#[kani::proof]
fn method_param_after_return() {
    let p = Holder(1).addr_of_param(5);
    let _v = unsafe { *p };
}

#[kani::proof]
fn self_after_return() {
    let p = Holder(1).addr_of_self();
    let _v = unsafe { (*p).0 };
}

#[inline(never)]
fn addr_of_generic<T>(v: T) -> *const T {
    &raw const v
}

#[kani::proof]
fn generic_param_after_return() {
    let p = addr_of_generic([1u8, 2, 3, 4]);
    let _v = unsafe { (*p)[2] };
}

#[inline(never)]
fn addr_of_element(a: [u32; 4], i: usize) -> *const u32 {
    &raw const a[i]
}

#[kani::proof]
fn element_after_return() {
    let i: usize = kani::any();
    kani::assume(i < 4);
    let p = addr_of_element([1, 2, 3, 4], i);
    let _v = unsafe { *p };
}

#[inline(never)]
fn as_raw(r: &u32) -> *const u32 {
    r
}

/// Borrows its parameter for a callee, which returns the address.
#[inline(never)]
fn addr_via_callee(v: u32) -> *const u32 {
    as_raw(&v)
}

#[kani::proof]
fn borrowed_for_callee_after_return() {
    let p = addr_via_callee(5);
    let _v = unsafe { *p };
}

/// Lets a closure borrow its parameter and take its address.
#[inline(never)]
fn addr_via_closure(v: u32) -> *const u32 {
    let addr = || &raw const v;
    addr()
}

#[kani::proof]
fn borrowed_by_closure_after_return() {
    let p = addr_via_closure(5);
    let _v = unsafe { *p };
}

/// A later call of the same function does not bring the earlier call's parameter back.
#[kani::proof]
fn read_after_later_call() {
    let p = addr_of_param(5);
    let _q = addr_of_param(6);
    let _v = unsafe { *p };
}

#[inline(never)]
fn addr_of_innermost(depth: u32, v: u32) -> *const u32 {
    if depth == 0 { &raw const v } else { addr_of_innermost(depth - 1, v) }
}

#[kani::proof]
#[kani::unwind(4)]
fn recursive_param_after_return() {
    let p = addr_of_innermost(2, 5);
    let _v = unsafe { *p };
}

static mut KEPT: *const u32 = std::ptr::null();

/// Keeps the address of the value it drops.
struct KeepsAddress(u32);

impl Drop for KeepsAddress {
    fn drop(&mut self) {
        unsafe { KEPT = &raw const self.0 };
    }
}

/// Drops its parameter, whose address only the drop takes.
#[inline(never)]
fn drop_param(k: KeepsAddress) {
    let _ = k.0;
}

#[kani::proof]
fn dropped_param_after_return() {
    drop_param(KeepsAddress(5));
    let _v = unsafe { *KEPT };
}
