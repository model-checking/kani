// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z valid-value-checks
//! Check that a reference to a slice-tailed type keeps its size under `isize::MAX` once the size
//! is rounded up to the type's alignment.
#![feature(ptr_metadata)]

use std::ptr;

#[repr(C)]
struct S {
    head: u64,
    tail: [u8],
}

/// Read a `&S` with metadata `len` from memory that holds the raw pointer.
fn read_ref(len: usize) {
    let x: u64 = 0;
    let fat: *const S = ptr::from_raw_parts(&x as *const u64 as *const (), len);
    let slot: (*const S,) = (fat,);
    let _r: &S = unsafe { *(&slot as *const (*const S,) as *const &S) };
}

/// 8 + len is `isize::MAX - 7`, a multiple of 8: the largest valid size.
#[kani::proof]
fn largest_valid_len() {
    read_ref(isize::MAX as usize - 15);
}

/// 8 + len is under `isize::MAX`, but rounds up to `isize::MAX + 1`.
#[kani::proof]
fn rounds_over_should_fail() {
    read_ref(isize::MAX as usize - 14);
}

#[kani::proof]
fn len_isize_max_should_fail() {
    read_ref(isize::MAX as usize);
}
