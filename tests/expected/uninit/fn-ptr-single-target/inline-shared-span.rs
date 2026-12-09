// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// compile-flags: -Zinline-mir=yes -Zmir-enable-passes=+Inline,-GVN
// kani-flags: -Z uninit-checks

//! MIR inlines the wrapper twice. Both indirect terminators retain its inner call's span.

#[inline(never)]
fn flip_bits(value: u8) -> u8 {
    value ^ 0x55
}

const TARGET: fn(u8) -> u8 = flip_bits;

#[inline(always)]
fn invoke(value: u8) -> u8 {
    TARGET(value) // Shared call span, checked in optimized MIR in the base/fix CI.
}

#[kani::proof]
fn shared_span_calls() {
    let first: u8 = kani::any();
    let second: u8 = kani::any();
    let left = invoke(first);
    let right = invoke(second);
    assert_eq!(left, first ^ 0x55);
    assert_eq!(right, second ^ 0x55);
}
