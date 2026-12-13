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
