// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z loop-contracts -Z unstable-options --prove-safety-only

//! A loop contract expression must be defined: a panic in it is a failure of the clause, also
//! with `--prove-safety-only`, which assumes that the program does not panic. Here the
//! expressions that `on_entry` and `prev` save index out of bounds.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

#[kani::proof]
fn on_entry_out_of_bounds() {
    let a = [1u8, 2, 3];
    let k: usize = kani::any();
    let mut i = 0;
    #[kani::loop_invariant(i <= 3 && on_entry(a[k]) > 0)]
    while i < 3 {
        i += 1;
    }
}

#[kani::proof]
fn prev_out_of_bounds() {
    let a = [1u8, 2, 3];
    let mut i: usize = 0;
    #[kani::loop_invariant(i <= 3 && prev(a[i + 1]) > 0)]
    while i < 3 {
        i += 1;
    }
}
