// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! Kani recognizes the internal covers of a contract check by their description and by the
//! function of `kani::internal` that reaches them. It used to look at the description only, so
//! a user cover with the same text was removed from the results and the counts, and a plain
//! proof whose cover is unsatisfiable failed as vacuous. Such a cover is now a user cover.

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
