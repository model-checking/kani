// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! Kani detects recursion through a closure, a function pointer and a trait object, and
//! checks the contracts by induction. With `n < 1_000_000`, unwinding the recursion instead
//! would not finish.

#[kani::requires(n < 1_000_000)]
#[kani::ensures(|&r| r == n)]
fn through_closure(n: u32) -> u32 {
    let step = |k: u32| if k == 0 { 0 } else { through_closure(k - 1) + 1 };
    step(n)
}

#[kani::proof_for_contract(through_closure)]
fn check_through_closure() {
    let _ = through_closure(kani::any());
}

#[kani::requires(n < 1_000_000)]
#[kani::ensures(|&r| r == n)]
fn through_fn_ptr(n: u32) -> u32 {
    let f: fn(u32) -> u32 = through_fn_ptr;
    if n == 0 { 0 } else { f(n - 1) + 1 }
}

#[kani::proof_for_contract(through_fn_ptr)]
fn check_through_fn_ptr() {
    let _ = through_fn_ptr(kani::any());
}

trait Step {
    fn step(&self, n: u32) -> u32;
}

struct Down;

impl Step for Down {
    fn step(&self, n: u32) -> u32 {
        through_dyn(n)
    }
}

#[kani::requires(n < 1_000_000)]
#[kani::ensures(|&r| r == n)]
fn through_dyn(n: u32) -> u32 {
    let s: &dyn Step = &Down;
    if n == 0 { 0 } else { s.step(n - 1) + 1 }
}

#[kani::proof_for_contract(through_dyn)]
fn check_through_dyn() {
    let _ = through_dyn(kani::any());
}

/// Recursion on some paths only.
#[kani::ensures(|&r| r < 10)]
fn digit(x: u32) -> u32 {
    if x < 10 { x } else { digit(x / 10) }
}

#[kani::proof_for_contract(digit)]
fn check_digit() {
    let _ = digit(kani::any());
}
