// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks -Z function-contracts -Z stubbing

//! The same precondition calls a known function pointer in each generated contract mode.

#[inline(never)]
fn is_nonzero(value: u8) -> bool {
    value != 0
}

const PRECONDITION: fn(u8) -> bool = is_nonzero;

#[inline(never)]
#[kani::requires(PRECONDITION(value))]
fn contracted(value: u8) -> u8 {
    value
}

#[kani::proof]
fn assert_contract() {
    assert!(contracted(42) == 42);
}

#[kani::proof_for_contract(contracted)]
fn check_contract() {
    assert!(contracted(42) == 42);
}

#[kani::proof]
#[kani::stub_verified(contracted)]
fn replace_contract() {
    let _ = contracted(42);
}

#[kani::proof]
fn plain_caller() {
    assert!(PRECONDITION(42));
}

#[inline(never)]
fn seed() {
    let mut destination = 0u8;
    unsafe { std::ptr::copy_nonoverlapping(&7, &mut destination, 1) };
    assert_eq!(destination, 7);
}

fn is_zero(value: u8) -> bool {
    value == 0
}

#[kani::requires(value < 100)]
fn checked_double(value: u8) -> u8 {
    value * 2
}

#[kani::proof]
#[kani::stub(is_nonzero, is_zero)]
fn stubbed_target() {
    seed();
    let call: fn(u8) -> bool = is_nonzero;
    assert!(call(0));
}

#[kani::proof]
fn target_with_contract() {
    seed();
    let call: fn(u8) -> u8 = checked_double;
    assert_eq!(call(1), 2);
}
