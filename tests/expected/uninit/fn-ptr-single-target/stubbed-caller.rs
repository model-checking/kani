// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks -Z stubbing

//! The original and stub bodies call the same target through a pointer at different spans.

#[inline(never)]
fn identity(value: u8) -> u8 {
    value
}

const TARGET: fn(u8) -> u8 = identity;

#[inline(never)]
fn caller(value: u8) -> u8 {
    TARGET(value)
}

#[inline(never)]
fn replacement(value: u8) -> u8 {
    TARGET(value ^ 0x55)
}

#[kani::proof]
fn original_caller() {
    let value = kani::any();
    assert_eq!(caller(value), value);
}

#[kani::proof]
#[kani::stub(caller, replacement)]
fn replaced_caller() {
    let value = kani::any();
    assert_eq!(caller(value), value ^ 0x55);
}
