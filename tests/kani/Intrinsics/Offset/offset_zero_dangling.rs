// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Regression test for `OffsetModel`:
//! - Zero offsets on dangling pointers stay free of `same_allocation_internal`.
//! - Symbolic offsets covering both zero and non-zero values work cleanly.
//! - `usize` offsets via `ToISize` work under `-Z uninit-checks`.

// kani-flags: -Z uninit-checks

use std::ptr::NonNull;

#[kani::proof]
fn offset_zero_dangling() {
    let p: *mut u32 = NonNull::dangling().as_ptr();
    unsafe {
        assert_eq!(p.offset(0), p);
        assert_eq!(p.add(0), p);
        assert_eq!(p.sub(0), p);
    }
}

#[kani::proof]
fn offset_symbolic_zero_dangling() {
    let p: *const u32 = NonNull::dangling().as_ptr();
    let n: usize = kani::any();
    kani::assume(n == 0);
    let q = unsafe { p.add(n) };
    assert_eq!(q, p);
}

#[kani::proof]
fn offset_symbolic_zero_and_nonzero() {
    let arr = [10u32, 20, 30, 40];
    let n: usize = kani::any_where(|n| *n <= arr.len());
    let p = unsafe { arr.as_ptr().add(n) };
    if n < arr.len() {
        assert_eq!(unsafe { *p }, arr[n]);
    } else {
        assert_eq!(p, unsafe { arr.as_ptr().add(arr.len()) });
    }
}
