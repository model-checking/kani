// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// compile-flags: -Zinline-mir=yes -Zmir-enable-passes=+Inline,-GVN
// kani-flags: -Z uninit-checks

//! Both inlined calls retain the wrapper's call span, but their known targets differ.

#[inline(never)]
fn identity(value: u8) -> u8 {
    value
}

#[inline(never)]
fn flip_bits(value: u8) -> u8 {
    value ^ 0x55
}

const IDENTITY: fn(u8) -> u8 = identity;
const FLIP: fn(u8) -> u8 = flip_bits;

#[inline(always)]
fn invoke(target: fn(u8) -> u8, value: u8) -> u8 {
    target(value)
}

#[kani::proof]
fn conflicting_targets() {
    let value = kani::any();
    // Both checks must be reachable even though an unsupported call stops its path.
    if kani::any() {
        assert!(invoke(IDENTITY, value) == value);
    } else {
        assert!(invoke(FLIP, value) == (value ^ 0x55));
    }
}

#[kani::proof]
fn agreeing_targets() {
    let first = kani::any();
    let second = kani::any();
    assert!(invoke(IDENTITY, first) == first);
    assert!(invoke(IDENTITY, second) == second);
}
