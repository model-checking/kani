// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zloop-contracts

//! A `return` or a `?` in a closure in the guard of a `matches!` pattern stays in the closure, so
//! it does not leave the clause. Kani used to scan the tokens of `matches!`, whose arguments do
//! not parse as expressions, and rejected these clauses at compile time.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

fn helper(x: u8) -> Option<u8> {
    x.checked_sub(1)
}

#[kani::requires(matches!(Some(x), Some(v) if (|| { return v > 0; })()))]
fn guard_return(x: u8) -> u8 {
    x - 1
}

#[kani::requires(matches!(Some(x), Some(v) if (|| -> Option<u8> { Some(helper(v)?) })().is_some()))]
fn guard_question(x: u8) -> u8 {
    x - 1
}

#[kani::proof_for_contract(guard_return)]
fn guard_return_check() {
    guard_return(kani::any());
}

#[kani::proof_for_contract(guard_question)]
fn guard_question_check() {
    guard_question(kani::any());
}

#[kani::proof]
fn loop_guard_return() {
    let mut i: u8 = 0;
    #[kani::loop_invariant(matches!(Some(i), Some(v) if (|| { return v <= 3; })()))]
    while i < 3 {
        i += 1;
    }
    assert!(i == 3);
}
