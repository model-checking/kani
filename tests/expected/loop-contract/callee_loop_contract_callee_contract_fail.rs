// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z loop-contracts -Z function-contracts

//! Call-site loop contracts inline the callee body, which would bypass a function contract on
//! the callee, so that combination is rejected.

#![feature(proc_macro_hygiene)]
#![feature(stmt_expr_attributes)]

#[kani::requires(true)]
fn loopy(x: u64) -> u64 {
    let mut s = 0;
    while s < x {
        s += 1;
    }
    s
}

#[kani::proof]
fn caller() {
    let n: u64 = kani::any();
    #[kani::loop_invariant(|acc: &u64| *acc <= n)]
    let y = loopy(n);
    assert!(y == n);
}
