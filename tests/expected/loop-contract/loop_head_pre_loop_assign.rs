// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z loop-contracts

//! The assignments before a loop with a contract stay before the loop, even when the block that
//! holds them comes after the blocks of the loop in the body. Here the check of the reference
//! made from a raw pointer splits the block before the loop, and the rest of that block, with the
//! two assignments of `v`, becomes the last block of the body. The loop contract transformation
//! must not run the first assignment again at the loop head.

#![feature(proc_macro_hygiene)]
#![feature(stmt_expr_attributes)]

#[kani::proof]
fn keeps_last_value() {
    let x: u8 = 0;
    let good: *const u8 = &raw const x;
    let _r: &u8 = unsafe { &*good };
    let mut v: u8 = 1;
    v = 2;
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 2)]
    while i < 2 {
        i += 1;
    }
    kani::assert(v == 2, "v keeps its last value");
}

#[kani::proof]
fn first_value_is_gone() {
    let x: u8 = 0;
    let good: *const u8 = &raw const x;
    let _r: &u8 = unsafe { &*good };
    let mut v: u8 = 1;
    v = 2;
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 2)]
    while i < 2 {
        i += 1;
    }
    kani::assert(v == 1, "v has its first value");
}

#[kani::proof]
fn null_store_kept() {
    let mut x: u8 = 0;
    let good: *mut u8 = &raw mut x;
    let _r: &u8 = unsafe { &*good };
    let mut p: *mut u8 = good;
    p = 0 as *mut u8;
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 2)]
    while i < 2 {
        i += 1;
    }
    unsafe { *p = 1 };
}
