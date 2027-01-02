// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z loop-contracts

//! Negative test: inlining a loop-containing callee must end the storage of its parameters when
//! the call returns, so a pointer to an inlined parameter is dead after the call.

#![feature(proc_macro_hygiene)]
#![feature(stmt_expr_attributes)]

fn addr_of_param(x: u64) -> *const u64 {
    let mut i = 0;
    while i < 1 {
        i += 1;
    }
    &raw const x
}

#[kani::proof]
fn use_after_return() {
    let n: u64 = kani::any();
    #[kani::loop_invariant(true)]
    let p = addr_of_param(n);
    let v = unsafe { *p };
    assert!(v == n);
}
