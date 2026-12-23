// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zloop-contracts

//! A `return` that a macro hides in a loop contract expression. The check of the contract macros
//! cannot see it, so Kani rejects it in MIR: it would skip the end of the clause evaluation, and
//! leave the clause depth raised, so that the following evaluations would check nothing.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

static mut G: u32 = 0;

macro_rules! write_and_return {
    () => {{
        unsafe { G = 1 };
        return;
    }};
}

fn in_decreases() {
    let mut i: u32 = 0;
    #[kani::loop_invariant(i <= 3)]
    #[kani::loop_decreases({ if i == 0 { write_and_return!() } 3 - i })]
    while i < 3 {
        i += 1;
    }
}

fn in_on_entry() {
    let mut i: u32 = 0;
    #[kani::loop_invariant(i <= 3 && on_entry({ if i == 0 { write_and_return!() } i }) == 0)]
    while i < 3 {
        i += 1;
    }
}

fn in_modifies() {
    let mut i: u32 = 0;
    #[kani::loop_invariant(i <= 3)]
    #[kani::loop_modifies({ if i == 0 { write_and_return!() } &i })]
    while i < 3 {
        i += 1;
    }
}

#[kani::proof]
fn check() {
    in_decreases();
    in_on_entry();
    in_modifies();
}
