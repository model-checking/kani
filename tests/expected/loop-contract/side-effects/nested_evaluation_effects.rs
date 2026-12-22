// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! A loop contract expression in a function that a precondition calls changes a local of that
//! function: here a target of `loop_modifies` writes `x`, which existed before the evaluation of
//! the targets but was created by the outer evaluation of the precondition. When the program
//! runs, `helper` returns false, so the precondition of `f`, which Kani asserts at the call
//! without `-Z function-contracts`, fails. Kani used to check only the outermost evaluation, and
//! reported `VERIFICATION:- SUCCESSFUL` for `caller`. The same write is reported when `helper`
//! runs outside of a clause (`control`). The check of the outer evaluation also missed a nested
//! effect on an object that existed before both, when the outer clause restores it after the
//! nested evaluation (`restored_by_outer`). A nested evaluation that writes and restores the
//! local itself is legitimate (`restored`).

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

fn helper() -> bool {
    let mut x: u32 = 0;
    let p = &raw mut x;
    let mut i: u32 = 0;
    #[kani::loop_invariant(i <= 2)]
    #[kani::loop_modifies(&i, { unsafe { *p = 7 }; p })]
    while i < 2 {
        i += 1;
    }
    x == 7
}

#[kani::requires(helper())]
fn f() -> u32 {
    1
}

#[kani::proof]
fn caller() {
    f();
}

#[kani::proof]
fn control() {
    let _ = helper();
}

fn restoring_helper() -> bool {
    let mut x: u32 = 0;
    let p = &raw mut x;
    let mut i: u32 = 0;
    #[kani::loop_invariant(i <= 2)]
    #[kani::loop_modifies(&i, { unsafe { *p = 7; *p = 0 }; p })]
    while i < 2 {
        i += 1;
    }
    x == 0
}

#[kani::requires(restoring_helper())]
fn g() -> u32 {
    1
}

#[kani::proof]
fn restored() {
    g();
}

static mut X: u32 = 0;

fn outer_restoring_helper(p: *mut u32) -> bool {
    let mut i: u32 = 0;
    #[kani::loop_invariant(i <= 2)]
    #[kani::loop_modifies(&i, { unsafe { *p = 7 }; p })]
    while i < 2 {
        i += 1;
    }
    let seven = unsafe { *p } == 7;
    unsafe { *p = 0 };
    seven
}

#[kani::requires(outer_restoring_helper(&raw mut X))]
fn h() -> u32 {
    1
}

#[kani::proof]
fn restored_by_outer() {
    h();
}
