// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zloop-contracts

//! A `requires` clause with a loop whose loop contract evaluates `loop_decreases` or `on_entry`
//! in the clause, followed by a write of the caller's memory. The loop contract macros nest these
//! evaluations in the evaluation of the clause, and the code after them is still part of the
//! clause, so the write is an effect. Kani used to stop the clause at the end of the nested
//! evaluation and report `VERIFICATION:- SUCCESSFUL` for the write harnesses: the precondition
//! changed `*p` from 0 to 1, so the body saw 1 and the postcondition held.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

#[kani::requires({
    let mut i: u8 = 3;
    #[kani::loop_invariant(i <= 3)]
    #[kani::loop_decreases(i)]
    while i > 0 {
        i -= 1;
    }
    unsafe { *p = 1 };
    true
})]
#[kani::ensures(|r| *r == 1)]
fn decreases_then_write(p: *mut u8) -> u8 {
    unsafe { *p }
}

#[kani::requires({
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 3 && on_entry(i) == 0)]
    while i < 3 {
        i += 1;
    }
    unsafe { *p = 1 };
    true
})]
#[kani::ensures(|r| *r == 1)]
fn on_entry_then_write(p: *mut u8) -> u8 {
    unsafe { *p }
}

// A clause with the same loop and no effect.
#[kani::requires({
    let mut i: u8 = 3;
    #[kani::loop_invariant(i <= 3)]
    #[kani::loop_decreases(i)]
    while i > 0 {
        i -= 1;
    }
    i == 0 && x > 0
})]
fn pure_loop(x: u8) -> u8 {
    x - 1
}

#[kani::proof_for_contract(decreases_then_write)]
fn decreases_then_write_check() {
    let mut v = 0u8;
    decreases_then_write(&mut v);
}

#[kani::proof_for_contract(on_entry_then_write)]
fn on_entry_then_write_check() {
    let mut v = 0u8;
    on_entry_then_write(&mut v);
}

#[kani::proof_for_contract(pure_loop)]
fn pure_loop_check() {
    pure_loop(kani::any());
}
