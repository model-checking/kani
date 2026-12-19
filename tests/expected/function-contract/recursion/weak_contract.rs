// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! A contract that holds but is too weak to be proved by induction: `count(n) == n <= 10`,
//! but from `count(n - 1) <= 10` Kani can only deduce `count(n) <= 11`. Kani checks the
//! contract by induction, so `check_count` fails. The stronger contract of `count_exact` can be
//! proved by induction.

#[kani::requires(n <= 10)]
#[kani::ensures(|&r| r <= 10)]
fn count(n: u32) -> u32 {
    if n == 0 { 0 } else { count(n - 1) + 1 }
}

#[kani::proof_for_contract(count)]
fn check_count() {
    let _ = count(kani::any());
}

#[kani::requires(n <= 10)]
#[kani::ensures(|&r| r == n)]
fn count_exact(n: u32) -> u32 {
    if n == 0 { 0 } else { count_exact(n - 1) + 1 }
}

#[kani::proof_for_contract(count_exact)]
fn check_count_exact() {
    let _ = count_exact(kani::any());
}
