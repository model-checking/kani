// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks -Z stubbing

//! A stub can change the pointee passed to an unmodified caller of a function pointer.

#[inline(never)]
fn write_padded(ptr: *mut u128) {
    unsafe { *(ptr as *mut (u8, u32, u64)) = (4, 4, 4) };
}

const WRITE: fn(*mut u128) = write_padded;

#[inline(never)]
fn inner(ptr: *mut u128) {
    WRITE(ptr);
}

#[inline(never)]
fn outer(first: *mut u128, _second: *mut u128) {
    inner(first);
}

#[inline(never)]
fn outer_stub(_first: *mut u128, second: *mut u128) {
    inner(second);
}

#[kani::proof]
fn original_ancestor() {
    let mut first = 0u128;
    let mut second = 0u128;
    outer(&raw mut first, &raw mut second);
    let _read: u128 = second;
}

#[kani::proof]
#[kani::stub(outer, outer_stub)]
fn replaced_ancestor() {
    let mut first = 0u128;
    let mut second = 0u128;
    outer(&raw mut first, &raw mut second);
    let _read: u128 = second; // The replacement writes padding into this value.
}

#[inline(never)]
fn caller(ptr: *mut u128) {
    WRITE(ptr);
}

#[inline(never)]
fn replacement(_ptr: *mut u128) {
    let mut local = 0u128;
    WRITE(&raw mut local);
}

#[kani::proof]
fn original_caller() {
    let mut value = 0u128;
    caller(&raw mut value);
}

#[kani::proof]
#[kani::stub(caller, replacement)]
fn replaced_caller() {
    let mut value = 0u128;
    caller(&raw mut value);
}
