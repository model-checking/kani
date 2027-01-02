// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z loop-contracts -Z function-contracts

//! A generic trait call whose resolved implementation has a function contract must be rejected
//! by call-site loop contracts rather than inlining the raw implementation body.

#![feature(proc_macro_hygiene)]
#![feature(stmt_expr_attributes)]

trait Loopy {
    fn run(&self, n: u64) -> u64;
}

struct Impl;

impl Loopy for Impl {
    #[kani::requires(true)]
    fn run(&self, n: u64) -> u64 {
        let mut s = 0;
        while s < n {
            s += 1;
        }
        s
    }
}

fn call_trait<T: Loopy>(t: &T, n: u64) -> u64 {
    #[kani::loop_invariant(|acc: &u64| *acc <= n)]
    t.run(n)
}

#[kani::proof]
fn caller() {
    let n: u64 = kani::any();
    let y = call_trait(&Impl, n);
    assert!(y == n);
}
