// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! A precondition that writes through a raw pointer argument, in the three modes in which Kani
//! evaluates a precondition: in the check of the contract, in its replacement
//! (`stub_verified`), and around the body of a function called by an ordinary harness. Kani used
//! to report `VERIFICATION:- SUCCESSFUL` for `caller`, although its assertion fails when the
//! program runs.

#[kani::requires({ unsafe { *p = 0 }; true })]
unsafe fn read(p: *mut u8) -> u8 {
    unsafe { *p }
}

#[kani::proof_for_contract(read)]
fn check_read() {
    let mut a: u8 = kani::any();
    let _ = unsafe { read(&raw mut a) };
}

#[kani::proof]
#[kani::stub_verified(read)]
fn caller() {
    let mut x: u8 = 1;
    let _ = unsafe { read(&raw mut x) };
    assert!(x == 0, "x is still 1");
}

#[kani::proof]
fn assert_mode() {
    let mut x: u8 = 1;
    let r = unsafe { read(&raw mut x) };
    assert!(r == 0);
}
