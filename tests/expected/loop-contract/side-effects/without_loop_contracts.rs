// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Loop contract expressions with effects, verified without `-Z loop-contracts`. Kani unwinds the
//! loops then, but the loop contract macros still evaluate the arguments of `on_entry` and
//! `prev`, the targets of `loop_modifies` and the measure of `loop_decreases` in the function, so
//! their effects are checked too. Kani used to report `VERIFICATION:- SUCCESSFUL` for each of these
//! harnesses without the option, although their assertions fail when the program runs: the
//! program never evaluates these expressions.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

#[kani::proof]
fn on_entry_write() {
    let mut x = 1u8;
    let q = &raw mut x;
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 2 && on_entry({ unsafe { *q = 0 }; 0u8 }) == 0)]
    while i < 2 {
        i += 1;
    }
    assert!(x == 0);
}

#[kani::proof]
fn prev_write() {
    let mut x = 1u8;
    let q = &raw mut x;
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 2 && prev({ unsafe { *q = 0 }; i }) < i)]
    while i < 2 {
        i += 1;
    }
    assert!(x == 0);
}

#[kani::proof]
fn loop_modifies_write() {
    let mut x = 1u8;
    let q = &raw mut x;
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 2)]
    #[kani::loop_modifies({ unsafe { *q = 0 }; &i })]
    while i < 2 {
        i += 1;
    }
    assert!(x == 0);
}

#[kani::proof]
fn loop_decreases_write() {
    let mut x = 1u8;
    let q = &raw mut x;
    let mut i: u8 = 2;
    #[kani::loop_invariant(i <= 2)]
    #[kani::loop_decreases({ unsafe { *q = 0 }; i })]
    while i > 0 {
        i -= 1;
    }
    assert!(x == 0);
}

#[kani::proof]
fn on_entry_assume() {
    let x = 1u8;
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 2 && on_entry({ kani::assume(false); 0u8 }) == 0)]
    while i < 2 {
        i += 1;
    }
    assert!(x == 0);
}
