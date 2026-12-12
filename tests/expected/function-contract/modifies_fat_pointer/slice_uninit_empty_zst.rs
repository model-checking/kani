// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing -Zuninit-checks --default-unwind 4

//! A raw slice `modifies` target of zero bytes needs no allocation, so an aligned dangling
//! pointer suffices.

use std::ptr::{self, NonNull};

/// # Safety
/// `dst` must be valid for writes of `len` words.
#[kani::modifies(ptr::slice_from_raw_parts_mut(dst, len))]
unsafe fn write_words(dst: *mut u64, len: usize) {
    for i in 0..len {
        unsafe { dst.add(i).write(42) };
    }
}

/// # Safety
/// `dst` must be aligned.
#[kani::modifies(ptr::slice_from_raw_parts_mut(dst, 2))]
unsafe fn write_units(dst: *mut ()) {
    unsafe {
        dst.write(());
        dst.add(1).write(());
    }
}

// `stub_verified` requires a proof of each contract.
#[kani::proof_for_contract(write_words)]
fn check_write_words() {
    let mut words = [0u64; 2];
    unsafe { write_words(words.as_mut_ptr(), 2) };
}

#[kani::proof_for_contract(write_units)]
fn check_write_units() {
    let mut units = [(); 2];
    unsafe { write_units(units.as_mut_ptr()) };
}

#[kani::proof]
#[kani::stub_verified(write_words)]
fn empty_dangling() {
    unsafe { write_words(NonNull::<u64>::dangling().as_ptr(), 0) };
    kani::cover!(true, "empty dangling target replaced");
}

#[kani::proof]
#[kani::stub_verified(write_units)]
fn zero_sized_elements() {
    unsafe { write_units(NonNull::<()>::dangling().as_ptr()) };
    kani::cover!(true, "zero-sized target replaced");
}
