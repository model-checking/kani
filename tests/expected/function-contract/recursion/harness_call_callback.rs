// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! Like `harness_call_reentry.rs`, for a recursion that Kani does not detect at compile time.
//! Calling the harness `check_ping` while the contract of `f` is being checked must not end
//! that check, so the re-entry of `f` through the function pointer still fails as unsupported.
//! Kani used to reset the state of the check at the start of every call to a harness, so the
//! re-entry started a new check, assumed `0 > 0`, and the false postcondition verified.

#[kani::ensures(|_| true)]
fn ping() {}

#[kani::proof_for_contract(ping)]
fn check_ping() {
    ping();
}

#[kani::requires({ if x == 5 { check_ping(); } x > 0 })]
#[kani::ensures(|&r| r == 1)]
fn f(cb: fn(u8) -> u8, x: u8) -> u8 {
    if x == 5 {
        let _ = cb(0);
        2
    } else {
        1
    }
}

fn visit(x: u8) -> u8 {
    f(visit, x)
}

#[kani::proof_for_contract(f)]
fn check_f() {
    f(visit, kani::any());
}
