// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zloop-contracts

//! An `on_entry` expression with an inner loop whose loop contract evaluates `loop_decreases` in
//! the expression. The loop contract macros nest that evaluation in the evaluation of `on_entry`,
//! and the code after it is still part of `on_entry`. Kani used to reject both harnesses at
//! compile time, as if the expression exited early. A write after the inner loop is an effect.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

#[kani::proof]
fn nested_pure() {
    let mut j: u8 = 0;
    #[kani::loop_invariant(j <= 2 && on_entry({
        let mut i: u8 = 3;
        #[kani::loop_invariant(i <= 3)]
        #[kani::loop_decreases(i)]
        while i > 0 {
            i -= 1;
        }
        i
    }) == 0)]
    while j < 2 {
        j += 1;
    }
    assert!(j == 2);
}

#[kani::proof]
fn nested_write() {
    let mut v = 0u8;
    let p = &raw mut v;
    let mut j: u8 = 0;
    #[kani::loop_invariant(j <= 2 && on_entry({
        let mut i: u8 = 3;
        #[kani::loop_invariant(i <= 3)]
        #[kani::loop_decreases(i)]
        while i > 0 {
            i -= 1;
        }
        unsafe { *p = 1 };
        i
    }) == 0)]
    while j < 2 {
        j += 1;
    }
    assert!(v == 0);
}
