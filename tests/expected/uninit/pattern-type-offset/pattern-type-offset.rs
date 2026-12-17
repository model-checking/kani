// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks

//! Checks that uninitialized bytes are caught in a field whose type wraps a pattern type, such as
//! `NonNull<T>` or `Box<T>`, when that field sits at a nonzero offset.
//! Regression test for <https://github.com/model-checking/kani/issues/5020>.

use std::alloc::{Layout, alloc, dealloc};
use std::ptr::NonNull;

#[repr(C)]
struct WithNonNull {
    a: u64,
    p: NonNull<u8>,
}

#[repr(C)]
struct WithBox {
    a: u64,
    b: Box<u8>,
}

#[repr(C)]
struct WithSlicePtr {
    a: u64,
    p: NonNull<[u8]>,
}

/// Reads a `T` from a fresh allocation where only the first `init_len` bytes are initialized.
fn read_partly_init<T>(init_len: usize) {
    let layout = Layout::new::<T>();
    unsafe {
        let base = alloc(layout);
        base.write_bytes(1, init_len);
        let value: T = std::ptr::read(base as *const T);
        std::mem::forget(value);
        dealloc(base, layout);
    }
}

#[kani::proof]
fn nonnull_field_uninit() {
    read_partly_init::<WithNonNull>(8); // ~ERROR: bytes 8..16 of `p` are uninitialized.
}

#[kani::proof]
fn box_field_uninit() {
    read_partly_init::<WithBox>(8); // ~ERROR: bytes 8..16 of `b` are uninitialized.
}

#[kani::proof]
fn slice_ptr_len_uninit() {
    read_partly_init::<WithSlicePtr>(16); // ~ERROR: the slice length at bytes 16..24 is uninitialized.
}

#[kani::proof]
fn nonnull_field_init_ok() {
    read_partly_init::<WithNonNull>(size_of::<WithNonNull>());
}
