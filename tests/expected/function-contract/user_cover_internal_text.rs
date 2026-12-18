// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! Kani recognizes its internal vacuity covers by their description and by a marker that no
//! user cover has (see `kani::internal::internal_cover`), and the covers of a contract check
//! also by their function. It used to look at the description only, so a user cover with the
//! same text was removed from the results and the counts, a plain proof whose cover is
//! unsatisfiable failed as vacuous, and a satisfied user cover with the text of the
//! automatic-harness cover hid the vacuity of a `proof_for_contract` harness
//! (`never_reaches_autoharness_text` verified). Such a cover is now a user cover.

#[kani::proof]
fn user_cover_unsat() {
    let x: u8 = kani::any();
    kani::cover!(x > 1 && x < 1, "proof_for_contract: an execution reaches the contract check");
}

#[kani::proof]
fn user_cover_sat() {
    let x: u8 = kani::any();
    kani::cover!(
        x == 1,
        "proof_for_contract: an execution satisfies the precondition of the contract"
    );
}

#[kani::proof]
fn user_cover_autoharness_unsat() {
    let x: u8 = kani::any();
    kani::cover!(x > 1 && x < 1, "autoharness: a generated input reaches `f`");
}

#[kani::modifies(p)]
#[kani::ensures(|_| *p == 1)]
fn set(p: &mut u8) {
    *p = 1;
}

/// Never reaches the check, so it is vacuous, whatever the user cover says.
#[kani::proof_for_contract(set)]
fn never_reaches_autoharness_text() {
    let mut p: u8 = kani::any();
    kani::cover!(true, "autoharness: a generated input reaches `set`");
    if p > 10 && p < 5 {
        set(&mut p);
    }
}
