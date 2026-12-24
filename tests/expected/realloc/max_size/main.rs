// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! The new size passed to `realloc`, rounded up to the alignment of the layout, must not exceed
//! `isize::MAX` (<https://doc.rust-lang.org/std/alloc/trait.GlobalAlloc.html#method.realloc>). See
//! <https://github.com/model-checking/kani/issues/5366>.

use std::alloc::{Layout, alloc, dealloc, realloc};

#[kani::proof]
fn realloc_too_large() {
    let layout = Layout::from_size_align(8, 1).unwrap();
    let new_size = (isize::MAX as usize) + 1;
    unsafe {
        let p = alloc(layout);
        let q = realloc(p, layout, new_size);
        dealloc(q, Layout::from_size_align_unchecked(new_size, 1));
    }
}

#[kani::proof]
fn realloc_rounded_up_too_large() {
    let layout = Layout::from_size_align(8, 8).unwrap();
    let new_size = isize::MAX as usize;
    unsafe {
        let p = alloc(layout);
        let q = realloc(p, layout, new_size);
        dealloc(q, Layout::from_size_align_unchecked(new_size, 8));
    }
}

#[kani::proof]
fn realloc_largest_size() {
    let layout = Layout::from_size_align(8, 1).unwrap();
    let new_size = isize::MAX as usize;
    unsafe {
        let p = alloc(layout);
        let q = realloc(p, layout, new_size);
        dealloc(q, Layout::from_size_align(new_size, 1).unwrap());
    }
}
