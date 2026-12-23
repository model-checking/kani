// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! Kani checks the contracts of mutually recursive functions by induction: while it checks
//! the contract of `is_even`, the call to `is_odd` asserts `is_odd`'s contract around its
//! body, and the call back to `is_even` uses `is_even`'s contract. With `x < 1000`,
//! unwinding the recursion instead would not finish.

#[kani::requires(x < 1000)]
#[kani::ensures(|&r| r == (x % 2 == 0))]
fn is_even(x: u32) -> bool {
    if x == 0 { true } else { is_odd(x - 1) }
}

#[kani::requires(x < 1000)]
#[kani::ensures(|&r| r == (x % 2 == 1))]
fn is_odd(x: u32) -> bool {
    if x == 0 { false } else { is_even(x - 1) }
}

#[kani::proof_for_contract(is_even)]
fn check_is_even() {
    let _ = is_even(kani::any());
}

#[kani::proof_for_contract(is_odd)]
fn check_is_odd() {
    let _ = is_odd(kani::any());
}

/// Only `is_even` has a contract: `is_odd` runs its body.
#[kani::requires(x < 1000)]
#[kani::ensures(|&r| r == (x % 3 == 0))]
fn mod3_is_zero(x: u32) -> bool {
    if x == 0 { true } else { mod3_is_two(x - 1) }
}

fn mod3_is_two(x: u32) -> bool {
    if x == 0 { false } else { mod3_is_one(x - 1) }
}

fn mod3_is_one(x: u32) -> bool {
    if x == 0 { false } else { mod3_is_zero(x - 1) }
}

#[kani::proof_for_contract(mod3_is_zero)]
fn check_mod3_is_zero() {
    let _ = mod3_is_zero(kani::any());
}
