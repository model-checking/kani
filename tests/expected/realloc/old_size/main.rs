// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! `realloc` must be given the layout the memory was allocated with
//! (<https://doc.rust-lang.org/std/alloc/trait.GlobalAlloc.html#method.realloc>). Kani checks the
//! size of that layout against the size of the allocation.

use std::alloc::{Layout, alloc, dealloc, realloc};

#[kani::proof]
fn realloc_old_size_too_small() {
    let layout = Layout::from_size_align(16, 8).unwrap();
    unsafe {
        let p = alloc(layout);
        let q = realloc(p, Layout::from_size_align(8, 8).unwrap(), 32);
        dealloc(q, Layout::from_size_align(32, 8).unwrap());
    }
}

#[kani::proof]
fn realloc_old_size_too_large() {
    let layout = Layout::from_size_align(8, 8).unwrap();
    unsafe {
        let p = alloc(layout);
        let q = realloc(p, Layout::from_size_align(16, 8).unwrap(), 32);
        dealloc(q, Layout::from_size_align(32, 8).unwrap());
    }
}

#[kani::proof]
fn realloc_same_layout() {
    let layout = Layout::from_size_align(8, 8).unwrap();
    unsafe {
        let p = alloc(layout);
        p.write(7);
        let q = realloc(p, layout, 32);
        assert!(*q == 7);
        dealloc(q, Layout::from_size_align(32, 8).unwrap());
    }
}

/// After a shrinking `realloc`, the next one is checked against the size the shrink left.
#[kani::proof]
fn realloc_shrink_then_grow() {
    let layout = Layout::from_size_align(16, 8).unwrap();
    unsafe {
        let p = alloc(layout);
        p.write(7);
        let q = realloc(p, layout, 4);
        let r = realloc(q, Layout::from_size_align(4, 8).unwrap(), 32);
        assert!(*r == 7);
        dealloc(r, Layout::from_size_align(32, 8).unwrap());
    }
}

#[kani::proof]
fn realloc_after_shrink_with_original_layout() {
    let layout = Layout::from_size_align(16, 8).unwrap();
    unsafe {
        let p = alloc(layout);
        let q = realloc(p, layout, 4);
        let r = realloc(q, layout, 32);
        dealloc(r, Layout::from_size_align(32, 8).unwrap());
    }
}
