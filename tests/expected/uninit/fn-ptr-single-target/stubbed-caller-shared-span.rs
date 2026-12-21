// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// compile-flags: -Zinline-mir=yes -Zmir-enable-passes=+Inline,-GVN
// kani-flags: -Z uninit-checks -Z stubbing

//! The stub passes a different pointee to the same indirect call in the inlined wrapper.

#[inline(never)]
fn write_padded(ptr: *mut u128) {
    unsafe { *(ptr as *mut (u8, u32, u64)) = (4, 4, 4) };
}

const WRITE: fn(*mut u128) = write_padded;

#[inline(always)]
fn invoke(ptr: *mut u128) {
    WRITE(ptr)
}

#[inline(never)]
fn caller(first: *mut u128, _second: *mut u128) {
    invoke(first);
}

#[inline(never)]
fn replacement_caller(_first: *mut u128, second: *mut u128) {
    invoke(second);
}

#[kani::proof]
fn original_caller() {
    let mut first = 0u128;
    let mut second = 0u128;
    caller(&raw mut first, &raw mut second);
    let _read: u128 = second;
}

#[kani::proof]
#[kani::stub(caller, replacement_caller)]
fn replaced_caller() {
    let mut first = 0u128;
    let mut second = 0u128;
    caller(&raw mut first, &raw mut second);
    let _read: u128 = second; // The replacement writes padding into this value.
}
