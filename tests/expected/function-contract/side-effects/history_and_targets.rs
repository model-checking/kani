// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! Writes in the clauses that Kani evaluates before the body: an `old` expression, a `modifies`
//! target, and a `panics_if` condition.

#[kani::modifies(p)]
#[kani::ensures(|_| old({ unsafe { *q = 5 }; *p }) == *p)]
fn keep(p: &mut u32, q: *mut u8) {}

#[kani::proof_for_contract(keep)]
fn old_check() {
    let mut x: u32 = kani::any();
    let mut y: u8 = 0;
    keep(&mut x, &raw mut y);
}

#[kani::proof]
#[kani::stub_verified(keep)]
fn old_replace() {
    let mut x: u32 = 1;
    let mut y: u8 = 0;
    keep(&mut x, &raw mut y);
    assert!(y == 0);
}

/// A modifies target that writes `*q` first.
fn poke_then(p: &u32, q: *mut u8) -> &u32 {
    unsafe { *q = 1 };
    p
}

#[kani::modifies(poke_then(p, q))]
fn set(p: &mut u32, q: *mut u8) {
    *p = 2;
}

#[kani::proof_for_contract(set)]
fn target_check() {
    let mut x: u32 = kani::any();
    let mut y: u8 = 0;
    set(&mut x, &raw mut y);
}

#[kani::proof]
#[kani::stub_verified(set)]
fn target_replace() {
    let mut x: u32 = 1;
    let mut y: u8 = 0;
    set(&mut x, &raw mut y);
    assert!(y == 0);
}

#[kani::panics_if({ unsafe { *q = 1 }; x == 0 })]
fn inv(x: u32, q: *mut u8) -> u32 {
    if x == 0 {
        panic!("zero")
    }
    100 / x
}

#[kani::proof_for_contract(inv)]
fn panics_if_check() {
    let mut y: u8 = 0;
    let _ = inv(kani::any(), &raw mut y);
}
