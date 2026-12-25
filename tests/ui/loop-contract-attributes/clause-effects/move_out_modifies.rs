// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zloop-contracts

//! A `loop_modifies` target that moves a value out of a variable of the program. It changes no
//! byte, but the program would no longer drop the value. Kani type-checks the targets as the body
//! of an `FnMut` closure, so the borrow checker rejects the move.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

struct D(u8);

impl Drop for D {
    fn drop(&mut self) {}
}

fn run() {
    let d = D(1);
    let x: u32 = 0;
    let mut i: u32 = 0;
    #[kani::loop_invariant(i <= 3)]
    #[kani::loop_modifies(&i, { core::mem::forget(d); &x })]
    while i < 3 {
        i += 1;
    }
}

#[kani::proof]
fn forget_in_loop_modifies() {
    run();
}
