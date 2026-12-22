// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z loop-contracts

//! Negative test: an explicit empty call-site `loop_modifies` clause must not be widened with a
//! caller-owned variable written by the callee loop.

#![feature(proc_macro_hygiene)]
#![feature(stmt_expr_attributes)]

#[kani::proof]
fn empty_modifies_for_each_fail() {
    let n: u64 = kani::any();
    let mut acc: u64 = 0;
    #[kani::loop_modifies()]
    #[kani::loop_invariant(acc <= n)]
    (0..n).for_each(|_| {
        if acc < n {
            acc += 1;
        }
    });
}
