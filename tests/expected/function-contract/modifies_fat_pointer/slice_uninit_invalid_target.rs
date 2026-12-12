// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing -Zuninit-checks --default-unwind 4

//! Replacing a function by its contract checks its raw slice `modifies` target before writing
//! any element. Each `stub_verified` harness violates one requirement of the target.

use std::alloc::{Layout, alloc};
use std::ptr;

const LAYOUT: Layout = Layout::new::<[u64; 4]>();

/// # Safety
/// `dst` must be valid for writes of `len` words.
#[kani::modifies(ptr::slice_from_raw_parts_mut(dst, len))]
unsafe fn write_words(dst: *mut u64, len: usize) {
    for i in 0..len {
        unsafe { dst.add(i).write(42) };
    }
}

unsafe fn backing() -> *mut u64 {
    let base = unsafe { alloc(LAYOUT) }.cast::<u64>();
    kani::assume(!base.is_null());
    base
}

// `stub_verified` requires a proof of the contract.
#[kani::proof_for_contract(write_words)]
fn check_write_words() {
    unsafe { write_words(backing().add(1), 2) };
}

#[kani::proof]
#[kani::stub_verified(write_words)]
fn target_out_of_bounds() {
    unsafe {
        // Words 1 to 3 are in the allocation, a fourth word would not be.
        write_words(backing().add(1), 4);
    }
}

#[kani::proof]
#[kani::stub_verified(write_words)]
fn target_misaligned() {
    unsafe {
        // Bytes 4 to 19 are in the allocation.
        write_words(backing().wrapping_byte_add(4), 2);
    }
}

#[kani::proof]
#[kani::stub_verified(write_words)]
fn target_null_empty() {
    unsafe {
        // Nothing is written, and the target must still be non-null.
        write_words(ptr::null_mut(), 0);
    }
}

#[kani::proof]
#[kani::stub_verified(write_words)]
fn target_too_large() {
    unsafe {
        // The byte size does not overflow `usize` but exceeds `isize::MAX`.
        write_words(backing(), isize::MAX as usize / 4);
    }
}
