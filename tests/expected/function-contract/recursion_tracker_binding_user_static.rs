// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! A user static with the name of the binding through which the contract macros reach the
//! recursion tracker must not collide with it, in a recursive contract and in a non-recursive one
//! (the macros generate the recursion closure for every contract).

#[allow(non_upper_case_globals, dead_code)]
static kani_recursion_tracker: bool = false;

#[kani::ensures(|r: &u8| *r == x)]
fn id(x: u8) -> u8 {
    x
}

#[kani::requires(n < 4)]
#[kani::ensures(|r: &u8| *r == n)]
#[kani::recursion]
fn count(n: u8) -> u8 {
    if n == 0 { 0 } else { count(n - 1) + 1 }
}

#[kani::proof_for_contract(id)]
fn check_id() {
    let _ = id(kani::any());
}

#[kani::proof_for_contract(count)]
fn check_count() {
    let _ = count(kani::any());
}
