// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z loop-contracts

//! Loop contract expressions that change nothing: a helper over a slice, a write to a `Cell`
//! that is undone before the end of the clause, `on_entry`, `prev`, and a measure.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

use std::cell::Cell;

fn in_bounds(i: usize, s: &[u8]) -> bool {
    i <= s.len()
}

#[kani::proof]
fn slice_invariant() {
    let s: [u8; 4] = kani::any();
    let mut i = 0;
    let mut acc: u32 = 0;
    #[kani::loop_invariant(in_bounds(i, &s) && acc <= (i as u32) * 255 && s.len() == 4)]
    while i < s.len() {
        acc += s[i] as u32;
        i += 1;
    }
    assert!(acc <= 4 * 255);
}

#[kani::proof]
fn restored_cell_invariant() {
    let c = Cell::new(3u8);
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= { let old = c.replace(0); c.set(old); old })]
    while i < 3 {
        i += 1;
    }
    assert!(c.get() == 3);
}

#[kani::proof]
fn history_and_measure() {
    let n: u32 = 3;
    let mut i: u32 = n;
    #[kani::loop_invariant(i <= n && on_entry(i) == n && prev(i) == i + 1)]
    #[kani::loop_decreases(i)]
    while i > 0 {
        i -= 1;
    }
    assert!(i == 0);
}
