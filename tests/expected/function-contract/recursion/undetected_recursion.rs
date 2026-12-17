// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! `apply` re-enters itself through a function pointer that the harness creates. Kani does
//! not detect this recursion before verification, so it unwinds it, which needs a bound. With
//! `#[kani::recursion]`, Kani uses the contract for the re-entry instead, and no bound is needed.

#[kani::requires(n < 5)]
#[kani::ensures(|&r| r == n)]
fn apply(f: fn(u32) -> u32, n: u32) -> u32 {
    if n == 0 { 0 } else { f(n - 1) + 1 }
}

fn call_apply(n: u32) -> u32 {
    apply(call_apply, n)
}

#[kani::proof_for_contract(apply)]
#[kani::unwind(7)]
fn check_apply() {
    let _ = apply(call_apply, kani::any());
}

#[kani::requires(n < 1_000_000)]
#[kani::ensures(|&r| r == n)]
#[kani::recursion]
fn apply_deep(f: fn(u32) -> u32, n: u32) -> u32 {
    if n == 0 { 0 } else { f(n - 1) + 1 }
}

fn call_apply_deep(n: u32) -> u32 {
    apply_deep(call_apply_deep, n)
}

#[kani::proof_for_contract(apply_deep)]
fn check_apply_deep() {
    let _ = apply_deep(call_apply_deep, kani::any());
}
