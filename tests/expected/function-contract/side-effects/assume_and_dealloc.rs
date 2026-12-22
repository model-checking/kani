// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! A clause must not make an assumption that may not hold, which would remove executions of the
//! caller of a replacement, and must not free memory that it did not allocate.

#[kani::requires({ kani::assume(x > 5); true })]
fn big(x: u32) -> u32 {
    x
}

#[kani::proof_for_contract(big)]
fn assume_check() {
    let _ = big(kani::any());
}

#[kani::proof]
#[kani::stub_verified(big)]
fn assume_replace() {
    let x: u32 = kani::any();
    let _ = big(x);
    // The replacement would make this assertion pass by assuming `x > 5`.
    assert!(x > 5);
}

#[kani::requires({ unsafe { drop(Box::from_raw(b)) }; true })]
unsafe fn free_it(b: *mut u32) {}

#[kani::proof_for_contract(free_it)]
fn dealloc_check() {
    let b = Box::into_raw(Box::new(1u32));
    unsafe { free_it(b) };
}

#[kani::proof]
#[kani::stub_verified(free_it)]
fn dealloc_replace() {
    let b = Box::into_raw(Box::new(1u32));
    unsafe { free_it(b) };
}
