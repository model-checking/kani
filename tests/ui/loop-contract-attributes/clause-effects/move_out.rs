// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zloop-contracts

//! A loop contract expression that moves a value out of a variable of the program. It changes no
//! byte, but the program would no longer drop the value at the end of its scope. Kani type-checks
//! the expression as the body of an `Fn` closure, so the borrow checker rejects the move.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

static mut DROPS: u32 = 0;

struct D(u8);

impl Drop for D {
    fn drop(&mut self) {
        unsafe { DROPS += 1 };
    }
}

fn run() {
    let d = D(1);
    let mut i: u32 = 0;
    #[kani::loop_invariant(i <= 3 && on_entry({ core::mem::forget(d); 0u8 }) == 0)]
    while i < 3 {
        i += 1;
    }
}

#[kani::proof]
fn forget_in_on_entry() {
    run();
}
