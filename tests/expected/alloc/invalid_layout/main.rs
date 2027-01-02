// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Creating a `Layout` with an alignment that is not a power of two, or with a size that is above
//! `isize::MAX` when rounded up to the alignment, is undefined behavior, whether or not the layout
//! reaches an allocator. See <https://github.com/model-checking/kani/issues/5424>.

#![feature(ptr_alignment_type)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::mem::Alignment;

#[kani::proof]
fn system_alloc_too_large() {
    let size = (isize::MAX as usize) + 8;
    unsafe {
        let layout = Layout::from_size_align_unchecked(size, 1);
        let p = System.alloc(layout);
        if !p.is_null() {
            System.dealloc(p, layout);
        }
    }
}

#[kani::proof]
fn unused_too_large() {
    let size = (isize::MAX as usize) + 1;
    let _layout = unsafe { Layout::from_size_align_unchecked(size, 1) };
}

#[kani::proof]
fn unused_rounded_up_too_large() {
    let size = isize::MAX as usize;
    let _layout = unsafe { Layout::from_size_align_unchecked(size, 2) };
}

#[kani::proof]
fn unused_align_not_power_of_two() {
    let align = 3;
    let _layout = unsafe { Layout::from_size_align_unchecked(8, align) };
}

#[kani::proof]
fn unused_alignment_too_large() {
    let size = isize::MAX as usize;
    let align = Alignment::new(2).unwrap();
    let _layout = unsafe { Layout::from_size_alignment_unchecked(size, align) };
}

/// An invalid layout is undefined behavior, not a panic.
#[kani::proof]
#[kani::should_panic]
fn invalid_layout_is_not_a_panic() {
    let size = (isize::MAX as usize) + 1;
    let _layout = unsafe { Layout::from_size_align_unchecked(size, 1) };
}

#[kani::proof]
fn any_valid_layout() {
    let size: usize = kani::any();
    let align: usize = kani::any();
    kani::assume(align.is_power_of_two());
    kani::assume(size <= isize::MAX as usize - (align - 1));
    let layout = unsafe { Layout::from_size_align_unchecked(size, align) };
    assert_eq!(layout.size(), size);
    assert_eq!(layout.align(), align);
}
