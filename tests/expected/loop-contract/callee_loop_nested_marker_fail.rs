// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z loop-contracts

//! Inlining a callee that itself contains a call-site `#[kani::loop_invariant]` must be
//! rejected rather than silently dropping the inner contract.

#![feature(proc_macro_hygiene)]
#![feature(stmt_expr_attributes)]

fn inner_loop(n: u64) -> u64 {
    let mut s = 0;
    while s < n {
        s += 1;
    }
    s
}

fn outer_helper(n: u64) -> u64 {
    #[kani::loop_invariant(false)]
    inner_loop(n)
}

#[kani::proof]
fn caller() {
    let n: u64 = kani::any();
    #[kani::loop_invariant(|acc: &u64| *acc <= n)]
    let y = outer_helper(n);
    assert!(y == n);
}
