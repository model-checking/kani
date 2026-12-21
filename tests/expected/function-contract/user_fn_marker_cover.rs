// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! Kani generates the code of its hooks only for the functions of the Kani library that carry
//! their marker. It used to honor the marker on any function, so a user function marked as the
//! internal-cover hook produced a cover that kani-driver took for an internal one. With the
//! text of the automatic-harness cover, it turned off the vacuity check of a contract harness:
//! `never_reaches` verified, although it never reaches the contract check. The marker of a user
//! function is now ignored, and the function is an ordinary function.

#[kanitool::fn_marker = "InternalCoverHook"]
#[inline(never)]
fn my_internal_cover(_cond: bool, _msg: &'static str) {}

#[kani::modifies(p)]
#[kani::ensures(|_| *p == 1)]
fn set(p: &mut u8) {
    *p = 1;
}

#[kani::proof_for_contract(set)]
fn never_reaches() {
    let mut p: u8 = kani::any();
    my_internal_cover(true, "autoharness: a generated input reaches `set`");
    if p > 10 && p < 5 {
        set(&mut p);
    }
}

#[kani::proof_for_contract(set)]
fn reaches() {
    let mut p: u8 = kani::any();
    my_internal_cover(true, "autoharness: a generated input reaches `set`");
    set(&mut p);
}
