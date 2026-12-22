// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! Kani checks the contracts of mutually recursive functions with `#[kani::recursion]` by
//! induction. While Kani checks the contract of `mutual_a`, the call to `mutual_b` asserts
//! `mutual_b`'s contract around its body, and the call back to `mutual_a` uses `mutual_a`'s
//! contract, which is sound. Kani used to reject this program. The attribute is deprecated and
//! has no effect.

#[kani::requires(x < 100)]
#[kani::ensures(|&result| result <= x)]
#[kani::recursion]
fn mutual_a(x: u32) -> u32 {
    if x == 0 { 0 } else { mutual_b(x - 1) }
}

#[kani::requires(x < 100)]
#[kani::ensures(|&result| result <= x)]
#[kani::recursion]
fn mutual_b(x: u32) -> u32 {
    if x == 0 { 0 } else { mutual_a(x - 1) }
}

#[kani::proof_for_contract(mutual_a)]
fn check_mutual_a() {
    let x: u32 = kani::any();
    mutual_a(x);
}
