// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! A clause evaluation nested in another one changes an object that the outer evaluation created.
//! The nested evaluation is the precondition of a function replaced by its contract (`g`), or an
//! expression of a loop contract (`on_entry`), in a helper that a precondition calls. The effect
//! of the nested evaluation is an effect: when the program runs, `helper` returns false, so the
//! precondition of `f` holds only for `n == 0`, and the assertion in the body holds. Kani used to
//! check only the outermost evaluation, which created the object, so it reported
//! `VERIFICATION:- SUCCESSFUL` for `check_stub` and `check_loop`, and the contract held vacuously
//! for `n != 0`. Each evaluation is now checked against the objects that existed when it started.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

#[kani::requires({ unsafe { *p = 7 }; true })]
fn g(p: *mut u32) {
    let _ = p;
}

/// The contract of `g` that `stub_verified` needs. Its precondition writes the memory of the
/// harness, so its check fails too.
#[kani::proof_for_contract(g)]
fn check_g() {
    let mut x: u32 = 0;
    g(&raw mut x);
}

fn stub_helper() -> bool {
    let mut x: u32 = 0;
    g(&raw mut x);
    x == 7
}

#[kani::requires(n == 0 || !stub_helper())]
fn f(n: u32) -> u32 {
    assert!(n == 0, "n is not 0");
    n
}

#[kani::proof_for_contract(f)]
#[kani::stub_verified(g)]
fn check_stub() {
    f(kani::any());
}

fn loop_helper() -> bool {
    let mut x: u32 = 0;
    let p = &raw mut x;
    let mut i: u32 = 0;
    #[kani::loop_invariant(i <= 2 && on_entry({ unsafe { *p = 7 }; 0u32 }) == 0)]
    while i < 2 {
        i += 1;
    }
    x == 7
}

#[kani::requires(n == 0 || !loop_helper())]
fn f_loop(n: u32) -> u32 {
    assert!(n == 0, "n is not 0");
    n
}

#[kani::proof_for_contract(f_loop)]
fn check_loop() {
    f_loop(kani::any());
}

/// A legitimate clause: the outer evaluation writes its own object, and the nested evaluation
/// only reads it.
fn pure_helper() -> bool {
    let mut x: u32 = 0;
    let p = &raw mut x;
    let mut i: u32 = 0;
    #[kani::loop_invariant(i <= 2 && on_entry(unsafe { *p }) == 0)]
    while i < 2 {
        i += 1;
    }
    x = 7;
    x == 7
}

#[kani::requires(pure_helper())]
fn f_pure(n: u32) -> u32 {
    n
}

#[kani::proof_for_contract(f_pure)]
fn check_pure() {
    f_pure(kani::any());
}
