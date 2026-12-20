// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zmem-predicates -Zstubbing
//! Check a contract that uses a memory predicate on a method of an `impl<T: PointeeSized>`
//! block, and that callers relying on that contract must pass a pointer that is valid for the
//! concrete `T`.
#![feature(extern_types)]
#![feature(sized_hierarchy)]

extern crate kani;

use kani::mem::can_dereference;
use std::marker::PointeeSized;

extern "C" {
    type Foreign;
}

struct RawRef<T: PointeeSized>(*const T);

impl<T: PointeeSized> RawRef<T> {
    #[kani::requires(can_dereference(self.0))]
    unsafe fn touch(&self) {
        let _r: &T = unsafe { &*self.0 };
    }
}

#[kani::proof_for_contract(RawRef::touch)]
fn check_touch_sized() {
    let var: u32 = kani::any();
    unsafe { RawRef(&var as *const u32).touch() };
}

#[kani::proof_for_contract(RawRef::touch)]
fn check_touch_slice() {
    let array: [u16; 4] = kani::any();
    let len: usize = kani::any_where(|len| *len <= 4);
    unsafe { RawRef(std::ptr::slice_from_raw_parts(array.as_ptr(), len)).touch() };
}

#[kani::proof]
#[kani::stub_verified(RawRef::touch)]
fn check_caller_valid() {
    let var: u32 = kani::any();
    unsafe { RawRef(&var as *const u32).touch() };
}

#[kani::proof]
#[kani::stub_verified(RawRef::touch)]
fn check_caller_out_of_bounds() {
    let array: [u32; 4] = kani::any();
    unsafe { RawRef(array.as_ptr().wrapping_add(4)).touch() };
}

#[kani::proof]
#[kani::stub_verified(RawRef::touch)]
fn check_caller_foreign() {
    let var: u64 = kani::any();
    unsafe { RawRef(&var as *const u64 as *const Foreign).touch() };
}
