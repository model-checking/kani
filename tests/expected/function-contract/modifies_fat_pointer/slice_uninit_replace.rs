// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing -Zuninit-checks --default-unwind 4

//! Replacing a function by its contract havocs a raw slice `modifies` target element by element,
//! so the target may be uninitialized memory. The havoc initializes the target only: reading a
//! word of the same allocation past it is still reported.
//! <https://github.com/model-checking/kani/issues/5181>

use std::alloc::{Layout, alloc, dealloc};
use std::ptr;

/// Room for a leading word, the two written words and a trailing word.
const LAYOUT: Layout = Layout::new::<[u64; 4]>();
const LEAD: u64 = 17;

/// # Safety
/// `dst` must be valid for writes of `len` words.
#[kani::modifies(ptr::slice_from_raw_parts_mut(dst, len))]
unsafe fn write_words(dst: *mut u64, len: usize) {
    for i in 0..len {
        unsafe { dst.add(i).write(42) };
    }
}

/// Allocates the backing words and initializes only the leading one.
unsafe fn backing() -> *mut u64 {
    let base = unsafe { alloc(LAYOUT) }.cast::<u64>();
    kani::assume(!base.is_null());
    unsafe { base.write(LEAD) };
    base
}

/// Reads both written words and checks the word before the target is unchanged.
unsafe fn read_written(base: *mut u64) -> (u64, u64) {
    let (lead, first, last) = unsafe { (*base, *base.add(1), *base.add(2)) };
    assert_eq!(lead, LEAD);
    (first, last)
}

#[kani::proof_for_contract(write_words)]
fn check_write_words() {
    unsafe {
        let base = backing();
        write_words(base.add(1), 2);
        assert_eq!(read_written(base), (42, 42));
        kani::cover!(true, "proof_for_contract: written words read");
        dealloc(base.cast(), LAYOUT);
    }
}

#[kani::proof]
#[kani::stub_verified(write_words)]
fn replace_initialized() {
    unsafe {
        let base = backing();
        base.add(1).write(0);
        base.add(2).write(0);
        write_words(base.add(1), 2);
        let _ = read_written(base);
        kani::cover!(true, "stub_verified, initialized target: written words read");
        dealloc(base.cast(), LAYOUT);
    }
}

#[kani::proof]
#[kani::stub_verified(write_words)]
fn replace_uninitialized() {
    unsafe {
        let base = backing();
        write_words(base.add(1), 2);
        let _ = read_written(base);
        kani::cover!(true, "stub_verified, uninitialized target: written words read");
        dealloc(base.cast(), LAYOUT);
    }
}

#[kani::proof]
#[kani::stub_verified(write_words)]
fn read_past_target() {
    unsafe {
        let base = backing();
        write_words(base.add(1), 2);
        let _ = read_written(base);
        kani::cover!(true, "stub_verified, before reading past the target: written words read");
        // Word 3 is in the allocation but past the target, so it stays uninitialized.
        std::hint::black_box(*base.add(3));
        dealloc(base.cast(), LAYOUT);
    }
}
