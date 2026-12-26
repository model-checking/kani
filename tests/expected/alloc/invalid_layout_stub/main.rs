// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z stubbing

//! The check for an invalid `Layout` follows the body of a stub: it applies when a function is
//! replaced by `Layout::from_size_align_unchecked`, but not when that function is itself replaced.

use std::alloc::Layout;

unsafe fn make_layout(_size: usize, _align: usize) -> Layout {
    Layout::new::<u8>()
}

#[kani::proof]
#[kani::stub(make_layout, Layout::from_size_align_unchecked)]
fn stubbed_by_constructor() {
    let size = (isize::MAX as usize) + 1;
    let _layout = unsafe { make_layout(size, 1) };
}

#[kani::proof]
#[kani::stub(Layout::from_size_align_unchecked, make_layout)]
fn constructor_is_stubbed() {
    let size = (isize::MAX as usize) + 1;
    let layout = unsafe { Layout::from_size_align_unchecked(size, 1) };
    assert_eq!(layout.size(), 1);
}
