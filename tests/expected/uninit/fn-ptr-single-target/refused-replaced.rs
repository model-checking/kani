// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks -Z stubbing -Z function-contracts

//! A call through a function pointer to a function whose body a stub or a contract replaces stays
//! unsupported: the points-to analysis reads the body before that replacement.

fn identity(value: u8) -> u8 {
    value
}

fn double(value: u8) -> u8 {
    value.wrapping_mul(2)
}

#[kani::requires(value < 100)]
fn checked_double(value: u8) -> u8 {
    value * 2
}

// The copy intrinsic initializes the destination and creates an analysis target.
#[inline(never)]
fn seed() {
    let source = 7u8;
    let mut destination = 0u8;
    unsafe { std::ptr::copy_nonoverlapping(&source, &mut destination, 1) };
    assert!(destination == source);
}

#[kani::proof]
#[kani::stub(identity, double)]
fn stubbed_target() {
    seed();
    let function: fn(u8) -> u8 = identity;
    assert!(function(1) == 2);
}

#[kani::proof]
fn target_with_contract() {
    seed();
    let function: fn(u8) -> u8 = checked_double;
    assert!(function(1) == 2);
}
