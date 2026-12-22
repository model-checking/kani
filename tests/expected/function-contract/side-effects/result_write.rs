// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! A postcondition that writes the result through a pointer: in a replacement, the caller would
//! see the written value instead of a value that the function can return.
#![allow(invalid_reference_casting)]

#[kani::ensures(|r: &u32| { unsafe { std::ptr::write(r as *const u32 as *mut u32, 0) }; true })]
fn seven() -> u32 {
    7
}

#[kani::proof_for_contract(seven)]
fn result_check() {
    let _ = seven();
}

#[kani::proof]
#[kani::stub_verified(seven)]
fn result_replace() {
    assert!(seven() == 0);
}
