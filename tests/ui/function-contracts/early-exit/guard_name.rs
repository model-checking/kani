// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! A clause that names the clause guard of its evaluation, marks it as done and then returns
//! through a macro, which the syntactic check of the contract macros does not see. Kani used to
//! accept the clause, and the guard no longer reported the early exit, so both harnesses passed:
//! the body and the postcondition were skipped. The guard now has mixed-site hygiene, so the
//! clause cannot name it.

macro_rules! leave {
    () => {
        return 0
    };
}

#[kani::requires({ if x == 0 { __kani_clause_guard.done = true; leave!() } true })]
#[kani::ensures(|r| *r == 7)]
fn f(x: u32) -> u32 {
    let _ = x;
    7
}

#[kani::proof_for_contract(f)]
fn check_f() {
    let _ = f(kani::any());
}

#[kani::proof]
#[kani::stub_verified(f)]
fn caller() {
    // `f(0)` returns 7 when the program runs.
    assert!(f(0) == 0);
}
