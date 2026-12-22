// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! A `return` in a precondition returns from the code that Kani generates for the contract
//! (https://github.com/model-checking/kani/issues/5364). Kani used to report
//! `VERIFICATION:- SUCCESSFUL` for both harnesses, although the assertion in `caller_body` fails
//! when the program runs.

fn helper(x: u32) -> Option<u32> {
    if x == 0 { None } else { Some(x) }
}

#[cfg_attr(kani, kani::requires({ if x == 0 { return None; } true }))]
#[cfg_attr(kani, kani::ensures(|r: &Option<u32>| *r == Some(5)))]
fn f(x: u32) -> Option<u32> {
    let _ = x;
    Some(5)
}

#[cfg(kani)]
#[kani::proof_for_contract(f)]
fn check_f() {
    let _ = f(kani::any());
}

fn caller_body() {
    // `f` always returns `Some(5)`, so this assertion fails when the program runs.
    assert!(f(0).is_none(), "f(0) is None");
}

#[cfg(kani)]
#[kani::proof]
#[kani::stub_verified(f)]
fn caller() {
    caller_body()
}

fn main() {
    caller_body()
}
