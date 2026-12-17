// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! Calling a harness while the contract of `count` is being checked does not end that check:
//! the recursive call of `count` still uses its contract, so the valid contract verifies. Kani
//! used to reset the state of the check at the start of every call to a harness, so the
//! recursive call started a second check of `count`, which failed.

#[kani::ensures(|_| true)]
fn ping() {}

#[kani::proof_for_contract(ping)]
fn check_ping() {
    ping();
}

#[kani::requires({ check_ping(); n <= 100 })]
#[kani::ensures(|&r| r == n)]
fn count(n: u8) -> u8 {
    if n == 0 { 0 } else { count(n - 1) + 1 }
}

#[kani::proof_for_contract(count)]
fn check_count() {
    count(kani::any());
}
