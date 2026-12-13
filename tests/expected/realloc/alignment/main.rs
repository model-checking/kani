// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! `realloc` must be given the layout the memory was allocated with, and the reallocated memory
//! keeps its alignment
//! (<https://doc.rust-lang.org/std/alloc/trait.GlobalAlloc.html#method.realloc>).

use std::alloc::{Layout, alloc, dealloc, realloc};

#[kani::proof]
fn realloc_wrong_alignment() {
    let layout = Layout::from_size_align(8, 16).unwrap();
    unsafe {
        let p = alloc(layout);
        let q = realloc(p, Layout::from_size_align(8, 8).unwrap(), 32);
        dealloc(q, Layout::from_size_align(32, 8).unwrap());
    }
}

#[kani::proof]
fn dealloc_after_realloc_wrong_alignment() {
    let layout = Layout::from_size_align(8, 16).unwrap();
    unsafe {
        let p = alloc(layout);
        let q = realloc(p, layout, 32);
        dealloc(q, Layout::from_size_align(32, 8).unwrap());
    }
}

#[kani::proof]
fn realloc_keeps_alignment() {
    let layout = Layout::from_size_align(8, 16).unwrap();
    unsafe {
        let p = alloc(layout);
        let q = realloc(p, layout, 32);
        dealloc(q, Layout::from_size_align(32, 16).unwrap());
    }
}
