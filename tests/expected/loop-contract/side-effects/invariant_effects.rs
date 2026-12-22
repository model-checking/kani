// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z loop-contracts

//! Loop invariants that change memory through a `Cell` and a `static mut`.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

use std::cell::Cell;

#[kani::proof]
fn cell_invariant() {
    let c = Cell::new(0u8);
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 3 && { c.set(c.get().wrapping_add(1)); true })]
    while i < 3 {
        i += 1;
    }
}

static mut EVALUATIONS: u32 = 0;

#[kani::proof]
fn static_invariant() {
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 3 && unsafe { EVALUATIONS += 1; true })]
    while i < 3 {
        i += 1;
    }
}
