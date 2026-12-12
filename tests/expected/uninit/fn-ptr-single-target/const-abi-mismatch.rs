// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks

//! The constant points to an item, but its Rust pointer type does not match the item's C ABI.

#[inline(never)]
extern "C" fn c_identity(value: u8) -> u8 {
    value
}

#[inline(never)]
fn rust_identity(value: u8) -> u8 {
    value
}

type CPointer = extern "C" fn(u8) -> u8;
type RustPointer = fn(u8) -> u8;

const MISMATCH: RustPointer =
    unsafe { std::mem::transmute::<CPointer, RustPointer>(c_identity as CPointer) };
const MATCH: RustPointer = rust_identity;

#[kani::proof]
fn abi_mismatch() {
    let value = kani::any();
    let _read = MISMATCH(value); // The unsupported-call check must stop here.
}

#[kani::proof]
fn matching_rust_abi() {
    let value = kani::any();
    assert_eq!(MATCH(value), value);
}
