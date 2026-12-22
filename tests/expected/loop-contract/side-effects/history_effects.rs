// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z loop-contracts

//! Writes in the expressions that the loop contract macros evaluate in the enclosing function:
//! the value that `on_entry` saves before the loop, the values that `prev` saves before the loop
//! and at the start of each iteration, and the invariant that the first iteration of a loop with
//! `prev` asserts when it leaves the loop.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

#[inline(never)]
fn bump(p: *mut u32) -> u32 {
    unsafe {
        *p += 1;
        *p
    }
}

#[kani::proof]
fn on_entry_write() {
    let mut w: u32 = 0;
    let p = &raw mut w;
    let mut i: u32 = 0;
    #[kani::loop_invariant(i <= 2 && on_entry(bump(p)) == 1)]
    while i < 2 {
        i += 1;
    }
}

#[kani::proof]
fn prev_write() {
    let mut w: u32 = 0;
    let p = &raw mut w;
    let mut i: u32 = 0;
    #[kani::loop_invariant(i <= 2 && prev(bump(p)) > 0)]
    while i < 2 {
        i += 1;
    }
}

#[inline(never)]
fn poke(p: *mut u32) -> bool {
    unsafe { *p = 7 };
    true
}

/// The first iteration leaves the loop: the invariant is asserted once, outside of the loop
/// contract.
#[kani::proof]
fn prev_first_exit_write() {
    let mut w: u32 = 0;
    let p = &raw mut w;
    let mut i: u32 = 0;
    #[kani::loop_invariant(i <= 1 && prev(i) <= i && poke(p))]
    while i < 1 {
        i += 1;
        if i == 1 {
            break;
        }
    }
}
