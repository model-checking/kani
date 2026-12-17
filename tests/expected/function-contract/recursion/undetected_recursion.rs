// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! Each function below re-enters itself through a function pointer or a trait object that the
//! harness creates. Kani does not detect this recursion at compile time, so it cannot check the
//! contract by induction, and the re-entry fails verification as an unsupported construct.
//! In particular, the re-entry does not assume the contract's precondition, so `with_requires`
//! does not pass vacuously (#5016).

#[kani::requires(n < 5)]
#[kani::ensures(|&r| r == n)]
fn apply(f: fn(u32) -> u32, n: u32) -> u32 {
    if n == 0 { 0 } else { f(n - 1) + 1 }
}

fn call_apply(n: u32) -> u32 {
    apply(call_apply, n)
}

#[kani::proof_for_contract(apply)]
fn check_apply() {
    let _ = apply(call_apply, kani::any());
}

trait Step {
    fn step(&self, n: u32) -> u32;
}

struct Recurse;

impl Step for Recurse {
    fn step(&self, n: u32) -> u32 {
        apply_dyn(self, n)
    }
}

#[kani::requires(n < 5)]
#[kani::ensures(|&r| r == n)]
fn apply_dyn(s: &dyn Step, n: u32) -> u32 {
    if n == 0 { 0 } else { s.step(n - 1) + 1 }
}

#[kani::proof_for_contract(apply_dyn)]
fn check_apply_dyn() {
    let _ = apply_dyn(&Recurse, kani::any());
}

#[kani::requires(x > 0)]
#[kani::ensures(|r| *r == 1)]
fn with_requires(callback: fn(u32) -> u32, x: u32) -> u32 {
    if x == 5 {
        let _ = callback(0);
        return 2;
    }
    1
}

fn call_with_requires(x: u32) -> u32 {
    with_requires(call_with_requires, x)
}

#[kani::proof_for_contract(with_requires)]
fn check_with_requires() {
    with_requires(call_with_requires, kani::any());
}
