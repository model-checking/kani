// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! The predicate of `kani::any_where` is user code, which may never hold: in a clause, its
//! assumption would remove executions of the program. Here it never holds for `x == 0`, so the
//! replacement would hide the failure of the caller's assertion.

#[kani::requires({ let _y: u8 = kani::any_where(|y: &u8| *y < x); true })]
fn f(x: u8) -> u8 {
    x
}

#[kani::proof_for_contract(f)]
fn f_check() {
    let _ = f(kani::any());
}

#[kani::proof]
#[kani::stub_verified(f)]
fn f_replace() {
    let x: u8 = kani::any();
    let _ = f(x);
    assert!(x != 0, "fails for x == 0 when the program runs");
}
