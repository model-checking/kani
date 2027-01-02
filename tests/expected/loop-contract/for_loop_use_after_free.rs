// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Check that a loop invariant on a `for` loop does not hide a use after free in the loop (#5365).
//! This test does not enable `-Z loop-contracts`: the loop is rewritten without it too.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

use std::alloc::{Layout, alloc, dealloc};

const LAYOUT: Layout = Layout::new::<[u8; 2]>();

fn alloc_one_two() -> *mut u8 {
    let p = unsafe { alloc(LAYOUT) };
    kani::assume(!p.is_null());
    unsafe { p.cast::<[u8; 2]>().write([1, 2]) };
    p
}

#[kani::proof]
#[kani::unwind(3)]
fn free_in_first_iteration() {
    let p = alloc_one_two();
    let s = unsafe { std::slice::from_raw_parts(p, 2) };
    #[kani::loop_invariant(true)]
    for v in s.iter() {
        if *v == 1 {
            unsafe { dealloc(p, LAYOUT) };
        }
    }
}

#[kani::proof]
#[kani::unwind(3)]
fn free_in_first_iteration_zip() {
    let p = alloc_one_two();
    let s = unsafe { std::slice::from_raw_parts(p, 2) };
    let other = [3u8, 4];
    #[kani::loop_invariant(true)]
    for (v, _) in s.iter().zip(other.iter()) {
        if *v == 1 {
            unsafe { dealloc(p, LAYOUT) };
        }
    }
}

/// No item is read after the memory is freed.
#[kani::proof]
#[kani::unwind(3)]
fn free_in_last_iteration() {
    let p = alloc_one_two();
    let s = unsafe { std::slice::from_raw_parts(p, 2) };
    #[kani::loop_invariant(true)]
    for v in s.iter() {
        if *v == 2 {
            unsafe { dealloc(p, LAYOUT) };
        }
    }
}
