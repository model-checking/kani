// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! Instances of a generic function may differ in whether they are recursive: here `f::<Rec>`
//! is recursive and `f::<Leaf>` is not. Kani keeps the contract replacement of `f::<Rec>`, to
//! check its contract by induction, even though it drops the one of `f::<Leaf>`. With
//! `n < 1_000_000`, unwinding the recursion instead would not finish.

trait Step {
    fn step(n: u32) -> u32;
}

struct Leaf;
struct Rec;

impl Step for Leaf {
    fn step(_n: u32) -> u32 {
        0
    }
}

impl Step for Rec {
    fn step(n: u32) -> u32 {
        if n == 0 { f::<Leaf>(n) } else { f::<Rec>(n - 1) + 1 }
    }
}

#[kani::requires(n < 1_000_000)]
#[kani::ensures(|&r| r <= n)]
fn f<T: Step>(n: u32) -> u32 {
    T::step(n)
}

/// `f::<Rec>` calls `f::<Leaf>`.
#[kani::proof_for_contract(f)]
fn check_rec() {
    let _ = f::<Rec>(kani::any());
}

/// A harness checks the contract of one instance (see `generic_two_checked_instances.rs`).
#[kani::proof_for_contract(f)]
fn check_leaf() {
    let _ = f::<Leaf>(kani::any());
}
