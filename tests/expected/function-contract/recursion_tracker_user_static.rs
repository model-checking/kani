// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! A user static that has the name of the static `#[kani::recursion]` uses to track re-entry
//! must keep naming the user's static inside the contract's closures. `get` returns the user's
//! `REENTRY`, whose value the proof does not fix (a contract harness makes statics
//! nondeterministic), so the postcondition `*r` does not hold and the proof must fail. When the
//! body inside the check closure named the tracker instead, which is true while the check runs,
//! the proof verified.

static mut REENTRY: bool = false;

#[kani::ensures(|r: &bool| *r)]
#[kani::recursion]
fn get(n: u8) -> bool {
    if n > 0 && n < 3 { get(n - 1) } else { unsafe { REENTRY } }
}

#[kani::proof_for_contract(get)]
fn check_get() {
    let _ = get(kani::any());
}
