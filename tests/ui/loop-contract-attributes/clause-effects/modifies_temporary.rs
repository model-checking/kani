// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! A `loop_modifies` target that borrows a temporary. The temporary is dropped in the evaluation
//! of the targets, so the target would not exist during the loop: the borrow checker rejects it.
//! The binding of the targets used to keep the temporary alive until the end of the enclosing
//! block, so its destructor ran after the loop, outside of the evaluation, and Kani reported
//! `VERIFICATION:- SUCCESSFUL` although the assertion fails when the program runs.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

static mut COUNT: u32 = 0;

struct Noisy;

impl Drop for Noisy {
    fn drop(&mut self) {
        unsafe { COUNT = 1 };
    }
}

fn run() {
    let mut i: u32 = 0;
    #[kani::loop_invariant(i <= 2)]
    #[kani::loop_modifies(&i, &Noisy)]
    while i < 2 {
        i += 1;
    }
}

#[kani::proof]
fn temporary_target() {
    run();
    // `COUNT` is 0 when the program runs.
    assert!(unsafe { COUNT } == 1);
}
