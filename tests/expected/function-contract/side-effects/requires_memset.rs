// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! A precondition that writes the caller's memory with a C function
//! (https://github.com/model-checking/kani/issues/3213). Kani used to report
//! `VERIFICATION:- SUCCESSFUL` for both harnesses, although the assertion in `caller_body` fails
//! when the program runs. A clause must not call a foreign function: Kani cannot see its effects.

use std::ffi::c_void;

extern "C" {
    fn memset(s: *mut c_void, c: i32, n: usize) -> *mut c_void;
}

#[kani::requires({ unsafe { memset(p as *mut c_void, 0, 1) }; true })]
unsafe fn read(p: *mut u8) -> u8 {
    unsafe { *p }
}

#[kani::proof_for_contract(read)]
fn check_read() {
    let mut a: u8 = kani::any();
    let _ = unsafe { read(&raw mut a) };
}

fn caller_body() {
    let mut x: u8 = 1;
    let _ = unsafe { read(&raw mut x) };
    // `read` does not write `x`, so this assertion fails when the program runs.
    assert!(x == 0, "x is still 1");
}

#[kani::proof]
#[kani::stub_verified(read)]
fn caller() {
    caller_body()
}
