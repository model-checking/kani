// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z loop-contracts

//! A loop invariant that writes the program's memory through a helper
//! (https://github.com/model-checking/kani/issues/3213). Kani used to report
//! `VERIFICATION:- SUCCESSFUL`, although the assertion fails when the program runs.

#![cfg_attr(kani, feature(stmt_expr_attributes))]
#![cfg_attr(kani, feature(proc_macro_hygiene))]

#[inline(never)]
fn set1(p: *mut u8) -> bool {
    unsafe { *p = 1 };
    true
}

#[cfg_attr(kani, kani::proof)]
fn check() {
    let mut x = 0u8;
    let p = &raw mut x;
    let mut i: usize = 0;
    #[cfg_attr(kani, kani::loop_invariant(i <= 2 && set1(p)))]
    while i < 2 {
        i += 1;
    }
    assert!(x == 1);
}
