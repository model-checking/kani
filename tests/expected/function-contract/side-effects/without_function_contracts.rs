// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Contract clauses with effects, verified without `-Z function-contracts`. Kani asserts the
//! contract of a function that a harness calls by default, so it evaluates the clauses without
//! the option too, and their effects are checked. Kani used to report
//! `VERIFICATION:- SUCCESSFUL` for each of these harnesses without the option, although their
//! assertions fail when the program runs: the program never evaluates the clauses.

#[kani::requires({ unsafe { *p = 0 }; true })]
unsafe fn read(p: *mut u8) -> u8 {
    unsafe { *p }
}

#[kani::proof]
fn requires_write() {
    let mut x: u8 = 1;
    let _ = unsafe { read(&raw mut x) };
    assert!(x == 0);
}

#[kani::ensures(|_| { unsafe { *p = 0 }; true })]
unsafe fn peek(p: *mut u8) -> u8 {
    unsafe { *p }
}

#[kani::proof]
fn ensures_write() {
    let mut x: u8 = 1;
    let _ = unsafe { peek(&raw mut x) };
    assert!(x == 0);
}

#[kani::requires({ kani::assume(false); true })]
fn id(v: u8) -> u8 {
    v
}

#[kani::proof]
fn requires_assume() {
    let x: u8 = id(1);
    assert!(x == 0);
}
