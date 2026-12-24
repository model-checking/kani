// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! The size of a `Layout`, rounded up to its alignment, is at most `isize::MAX`
//! (<https://doc.rust-lang.org/std/alloc/struct.Layout.html>). Kani checks the layout passed to
//! `alloc` and `alloc_zeroed`. See <https://github.com/model-checking/kani/issues/5366>.

use std::alloc::{Layout, alloc, alloc_zeroed, dealloc};

#[kani::proof]
fn alloc_too_large() {
    let size = (isize::MAX as usize) + 8;
    let layout = unsafe { Layout::from_size_align_unchecked(size, 1) };
    let p = unsafe { alloc(layout) };
    if !p.is_null() {
        unsafe {
            *p = 1;
            dealloc(p, layout);
        }
    }
}

#[kani::proof]
fn alloc_rounded_up_too_large() {
    let size = isize::MAX as usize;
    unsafe {
        let layout = Layout::from_size_align_unchecked(size, 2);
        let p = alloc(layout);
        dealloc(p, layout);
    }
}

#[kani::proof]
fn alloc_zeroed_too_large() {
    let size = (isize::MAX as usize) + 1;
    unsafe {
        let layout = Layout::from_size_align_unchecked(size, 1);
        let p = alloc_zeroed(layout);
        dealloc(p, layout);
    }
}

#[kani::proof]
fn alloc_zeroed_rounded_up_too_large() {
    let size = isize::MAX as usize;
    unsafe {
        let layout = Layout::from_size_align_unchecked(size, 2);
        let p = alloc_zeroed(layout);
        dealloc(p, layout);
    }
}

#[kani::proof]
fn alloc_largest_size() {
    let layout = Layout::from_size_align(isize::MAX as usize, 1).unwrap();
    unsafe {
        let p = alloc(layout);
        dealloc(p, layout);
        let q = alloc_zeroed(layout);
        dealloc(q, layout);
    }
}
