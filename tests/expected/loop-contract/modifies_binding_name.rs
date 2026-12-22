// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z loop-contracts

//! The binding that the loop modifies clause creates doesn't shadow a variable of the program
//! with the same name. A target, the loop body and the code after the loop see the program's
//! variable, and the compiler still finds the clause: a write to a place that the clause
//! doesn't list fails.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

#[kani::proof]
fn target_named_like_binding() {
    let mut x: u8 = 0;
    let kani_loop_modifies: *mut u8 = &raw mut x;
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 3)]
    #[kani::loop_modifies(&i, kani_loop_modifies)]
    while i < 3 {
        i += 1;
        unsafe { *kani_loop_modifies = i };
    }
    let p: *mut u8 = kani_loop_modifies;
    assert!(i == 3);
    assert!(p == &raw mut x);
}

#[kani::proof]
fn unlisted_write() {
    let mut x: u8 = 0;
    let mut y: u8 = 0;
    let kani_loop_modifies: *mut u8 = &raw mut x;
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 3)]
    #[kani::loop_modifies(&i, kani_loop_modifies)]
    while i < 3 {
        i += 1;
        y = i;
    }
    assert!(y <= 3);
}
