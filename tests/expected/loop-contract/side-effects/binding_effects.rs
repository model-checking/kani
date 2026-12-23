// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z loop-contracts

//! Writes while Kani computes the targets of a `loop_modifies` clause and the measure of a
//! `loop_decreases` clause.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

#[inline(never)]
fn touch(p: *mut u32) -> *mut u32 {
    unsafe { *p = 9 };
    p
}

#[kani::proof]
fn loop_modifies_write() {
    let mut w: u32 = 0;
    let p = &raw mut w;
    let mut i: u32 = 0;
    #[kani::loop_invariant(i <= 2)]
    #[kani::loop_modifies(&i, touch(p))]
    while i < 2 {
        i += 1;
    }
}

#[inline(never)]
fn measure(p: *mut u32, i: u32) -> u32 {
    unsafe { *p = 9 };
    2 - i
}

#[kani::proof]
fn loop_decreases_write() {
    let mut w: u32 = 0;
    let p = &raw mut w;
    let mut i: u32 = 0;
    #[kani::loop_invariant(i <= 2)]
    #[kani::loop_decreases(measure(p, i))]
    while i < 2 {
        i += 1;
    }
}
