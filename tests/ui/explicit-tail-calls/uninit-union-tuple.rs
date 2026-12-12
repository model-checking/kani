// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks

//! A union argument and a trailing tuple make the uninit visitor inspect the
//! callee's parameters before reachability visits its body.

#![feature(explicit_tail_calls)]
#![allow(incomplete_features)]

union Byte {
    value: u8,
}

fn target(value: Byte, tail: (u8,)) -> u8 {
    unsafe { value.value + tail.0 }
}

#[inline(never)]
fn forward(value: Byte, tail: (u8,)) -> u8 {
    become target(value, tail)
}

#[kani::proof]
fn tail_call_with_union_argument() {
    assert_eq!(forward(Byte { value: 1 }, (2,)), 3);
}
