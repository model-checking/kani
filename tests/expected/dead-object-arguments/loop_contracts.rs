// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z loop-contracts

//! Checks that ending the lifetime of parameters when a function returns works with loop
//! contracts, in a function that reads its parameter through a pointer in the loop condition,
//! and in a `for` loop over an array parameter.

#![feature(proc_macro_hygiene)]
#![feature(stmt_expr_attributes)]

#[inline(never)]
fn count_to(n: u32) -> u32 {
    let p = &raw const n;
    let mut i = 0;
    #[kani::loop_invariant(i <= n)]
    while i < unsafe { *p } {
        i += 1;
    }
    i
}

#[kani::proof]
fn loop_reads_param() {
    let n: u32 = kani::any();
    assert_eq!(count_to(n), n);
}

#[inline(never)]
fn sum(a: [u8; 4]) -> u32 {
    let mut s: u32 = 0;
    #[kani::loop_invariant(s <= kani::index as u32 * 255)]
    for x in a {
        s += x as u32;
    }
    s
}

#[kani::proof]
fn for_loop_over_param() {
    let a: [u8; 4] = kani::any();
    assert!(sum(a) <= 4 * 255);
}
