// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! A panic while a clause is evaluated is a failure of the clause: a clause must be defined
//! wherever Kani evaluates it. It is not a panic of the program, so `should_panic` does not
//! accept it.

#[kani::requires(100 / y > 1)]
fn div(y: u8) -> u8 {
    y
}

#[kani::proof_for_contract(div)]
fn requires_panics_check() {
    let _ = div(kani::any());
}

/// The precondition panics for `y == 0`, which is not the expected panic of the harness.
#[kani::proof]
#[kani::stub_verified(div)]
#[kani::should_panic]
fn requires_panics_should_panic() {
    let _ = div(0);
}

fn first(v: &[u8]) -> u8 {
    v[0]
}

/// A helper of the postcondition panics for an empty slice.
#[kani::ensures(|r: &u8| first(v) <= *r || v.is_empty())]
fn head(v: &[u8]) -> u8 {
    if v.is_empty() { 0 } else { v[0] }
}

#[kani::proof_for_contract(head)]
fn helper_panics_check() {
    let v: [u8; 1] = kani::any();
    let empty: bool = kani::any();
    let _ = head(if empty { &v[..0] } else { &v[..] });
}

/// A panic of the function itself is still a panic of the program.
#[kani::requires(y > 0)]
fn checked(y: u8) -> u8 {
    assert!(y != 1, "y is one");
    y
}

#[kani::proof]
#[kani::should_panic]
fn body_panics_should_panic() {
    let _ = checked(1);
}
