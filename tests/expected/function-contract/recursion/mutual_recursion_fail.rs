// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! The induction hypothesis for mutually recursive functions does not hide a wrong contract:
//! `is_even` claims to always return `true`, but `is_even(1)` returns `is_odd(0)`, which is
//! `false`.

#[kani::requires(x < 100)]
#[kani::ensures(|&r| r)]
fn is_even(x: u32) -> bool {
    if x == 0 { true } else { is_odd(x - 1) }
}

#[kani::requires(x < 100)]
#[kani::ensures(|&r| r == (x % 2 == 1))]
fn is_odd(x: u32) -> bool {
    if x == 0 { false } else { is_even(x - 1) }
}

#[kani::proof_for_contract(is_even)]
fn check_is_even() {
    let _ = is_even(kani::any());
}
