// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z loop-contracts

//! A variable of the program whose name starts like the variables in which the loop contract
//! macros save values. Kani recognizes those variables by the macro expansion that declares
//! them, not by their name, so a write to this one is an effect of the clause.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

fn run() -> u32 {
    let mut __kani_prev_var_user: u32 = 0;
    let mut i: u32 = 0;
    #[kani::loop_invariant(i <= 3)]
    #[kani::loop_modifies({ __kani_prev_var_user += 1; &i })]
    while i < 3 {
        i += 1;
    }
    __kani_prev_var_user
}

#[kani::proof]
fn reserved_prefix_write() {
    let _ = run();
}
