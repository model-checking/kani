// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! A `proof_for_contract` harness is also an ordinary function. Calling it while the contract
//! of `f` is being checked must not end that check: the recursive call `f(0)` below must still
//! use the contract of `f`, which asserts its precondition. Kani used to reset the state of the
//! check at the start of every call to a harness, so `f(0)` started a new check, assumed
//! `0 > 0`, and the false postcondition verified.

#[kani::ensures(|_| true)]
fn ping() {}

#[kani::proof_for_contract(ping)]
fn check_ping() {
    ping();
}

#[kani::requires({ if x == 5 { check_ping(); } x > 0 })]
#[kani::ensures(|&r| r == 1)]
fn f(x: u8) -> u8 {
    if x == 5 {
        let _ = f(0);
        2
    } else {
        1
    }
}

#[kani::proof_for_contract(f)]
fn check_f() {
    f(kani::any());
}
