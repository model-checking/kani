// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! A `should_panic` contract harness that checks nothing fails as vacuous, even if it panics.
//! Its status line says why: `panics_first` panics before it calls the function, so the
//! contract check is never reached, and no input of `pre_never` satisfies the precondition. The
//! status line used to say "encountered failures other than panics" for `panics_first`, which
//! has no such failure.

#[kani::requires(x < 10)]
#[kani::ensures(|&r| r == x)]
fn id(x: u8) -> u8 {
    x
}

/// Panics before the check, on every path.
#[kani::proof_for_contract(id)]
#[kani::should_panic]
fn panics_first() {
    let v: [u8; 1] = [0];
    let i: usize = kani::any();
    kani::assume(i >= 1);
    let x = v[i];
    id(x);
}

#[kani::proof_for_contract(id)]
#[kani::should_panic]
fn pre_never() {
    id(20);
}

#[kani::ensures(|&r| r == x)]
fn checked(x: u8) -> u8 {
    assert!(x != 7, "x is not 7");
    x
}

/// The check panics, as the harness expects.
#[kani::proof_for_contract(checked)]
#[kani::should_panic]
fn check_panics() {
    checked(7);
}
