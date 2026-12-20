// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// Regression test: a raw borrow of the place behind a null, misaligned or dangling pointer
// (`&raw const *ptr`, `addr_of!(*ptr)`) creates a pointer without accessing the place, which is
// not undefined behavior. MIR optimizations fold most such borrows into a copy of the pointer;
// these keep theirs (the borrow changes the pointer's mutability, or the pointer was freed), and
// must get none of the checks of a reference to the place.

use std::ptr;

#[kani::proof]
fn raw_borrow_const_of_mut_misaligned() {
    let p = ptr::without_provenance_mut::<i32>(1);
    let q = unsafe { &raw const *p };
    assert!(q.addr() == 1);
}

#[kani::proof]
fn raw_borrow_const_of_mut_null() {
    let p = ptr::without_provenance_mut::<i32>(0);
    let q = unsafe { &raw const *p };
    assert!(q.is_null());
}

#[kani::proof]
fn raw_borrow_dangling() {
    let p = Box::into_raw(Box::new(5i32));
    unsafe { drop(Box::from_raw(p)) };
    let q = unsafe { &raw const *p };
    assert!(q == p as *const i32);
}
