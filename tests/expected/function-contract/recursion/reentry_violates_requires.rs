// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! A re-entry that violates the precondition fails the check (#5016). Before Kani detected
//! the recursion, the re-entry of `f` assumed the precondition, which removed the path where
//! `f(5)` returns 2, so the false postcondition was verified. See `undetected_recursion.rs` for
//! a re-entry through a function pointer that the harness creates.

#[kani::requires(x > 0)]
#[kani::ensures(|r| *r == 1)]
fn f(x: u32) -> u32 {
    if x == 5 {
        let _ = f(0);
        return 2;
    }
    1
}

#[kani::proof_for_contract(f)]
fn check_f() {
    f(kani::any());
}
