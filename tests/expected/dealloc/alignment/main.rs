// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! `dealloc` must be given the layout the memory was allocated with
//! (<https://doc.rust-lang.org/std/alloc/trait.GlobalAlloc.html#tymethod.dealloc>). Kani checks
//! the alignment of that layout against the alignment of the allocation.

use std::alloc::{Layout, alloc, dealloc};

#[kani::proof]
fn dealloc_wrong_alignment() {
    unsafe {
        let p = alloc(Layout::from_size_align(8, 8).unwrap());
        dealloc(p, Layout::from_size_align(8, 1).unwrap());
    }
}

/// A `Box<[i32; 5]>` freed as a `Box<[u8; 20]>`: same size, alignment 1 instead of 4.
#[kani::proof]
fn box_freed_as_other_alignment() {
    let b: Box<[i32; 5]> = Box::new([1, 2, 3, 4, 5]);
    let raw = Box::into_raw(b) as *mut [u8; 20];
    drop(unsafe { Box::from_raw(raw) });
}

/// Only the allocation the pointer points to counts.
#[kani::proof]
fn dealloc_one_of_two() {
    let a = Layout::from_size_align(8, 8).unwrap();
    let b = Layout::from_size_align(8, 2).unwrap();
    unsafe {
        let p = alloc(a);
        let q = alloc(b);
        let (r, l, s, m) = if kani::any() { (p, a, q, b) } else { (q, b, p, a) };
        dealloc(r, l);
        dealloc(s, m);
    }
}
