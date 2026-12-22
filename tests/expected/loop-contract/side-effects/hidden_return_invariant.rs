// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z loop-contracts

//! A loop invariant that writes the program's memory and then returns early through a `return`
//! that a macro hides. The `return` leaves the invariant closure, which `run_loop_contract_fn`
//! calls: the effect check after the call still runs.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

static mut G: u32 = 0;

macro_rules! write_and_return_true {
    () => {{
        unsafe { G = 1 };
        return true;
    }};
}

fn invariant_return() {
    let mut i: u32 = 0;
    #[kani::loop_invariant({ if i == 1 { write_and_return_true!() } i <= 3 })]
    while i < 3 {
        i += 1;
    }
}

#[kani::proof]
fn check_invariant_return() {
    invariant_return();
}
