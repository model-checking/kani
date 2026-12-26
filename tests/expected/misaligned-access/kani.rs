// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! A user crate named `kani` (this file's name) with a module `mem_init`: the paths of its
//! functions are `kani::mem_init::*`, like those of Kani's instrumentation models, which Kani
//! leaves out of its alignment check. This code is the program's and must be checked. The accesses
//! are discriminant reads and slice elements, which only Kani's check covers, and a plain read.
//! Miri reports each harness without `ok` in its name as undefined behavior.

use std::hint::black_box;
use std::ptr;

/// A pointer `offset` bytes past the start of an 8-aligned buffer.
fn at<T>(buf: &mut [u64; 4], offset: usize) -> *mut T {
    unsafe { (buf.as_mut_ptr() as *mut u8).add(offset).cast() }
}

/// Its functions are `kani::mem_init::*`.
mod mem_init {
    pub unsafe fn is_some(p: *const Option<u32>) -> bool {
        unsafe { matches!(*p, Some(_)) }
    }

    pub unsafe fn write_element(s: *mut [u32], i: usize, v: u32) {
        unsafe { (*s)[i] = v }
    }

    pub unsafe fn read(p: *const u32) -> u32 {
        unsafe { *p }
    }
}

mod helpers {
    pub unsafe fn is_some(p: *const Option<u32>) -> bool {
        unsafe { matches!(*p, Some(_)) }
    }
}

#[kani::proof]
fn crate_kani_mem_init_discriminant() {
    let mut buf = [0u64; 4];
    black_box(unsafe { mem_init::is_some(at(&mut buf, 1)) });
}

#[kani::proof]
fn crate_kani_mem_init_slice_write() {
    let mut buf = [0u64; 4];
    let s = ptr::slice_from_raw_parts_mut(at::<u32>(&mut buf, 1), 4);
    unsafe { mem_init::write_element(s, 2, 9) };
}

#[kani::proof]
fn crate_kani_mem_init_read() {
    let mut buf = [0u64; 4];
    black_box(unsafe { mem_init::read(at(&mut buf, 1)) });
}

/// Control: the same discriminant read in a module with another name.
#[kani::proof]
fn helpers_discriminant() {
    let mut buf = [0u64; 4];
    black_box(unsafe { helpers::is_some(at(&mut buf, 1)) });
}

#[kani::proof]
fn aligned_ok() {
    let mut buf = [0u64; 4];
    black_box(unsafe { mem_init::is_some(at(&mut buf, 8)) });
    let s = ptr::slice_from_raw_parts_mut(at::<u32>(&mut buf, 4), 4);
    unsafe { mem_init::write_element(s, 2, 9) };
    black_box(unsafe { mem_init::read(at(&mut buf, 4)) });
}
