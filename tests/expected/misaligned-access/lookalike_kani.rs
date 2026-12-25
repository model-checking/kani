// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! User code whose path looks like that of Kani's instrumentation models: this crate's name ends in
//! `kani` and it has modules `mem_init` and `valid_value`, and a module `proofs_kani` has one too.
//! Kani leaves its models out of its alignment check, but this code must still be checked. The
//! accesses are ones that only Kani's check covers: discriminant reads, slice elements, and
//! `ptr::read` in the standard library. Miri reports each harness without `ok` in its name as
//! undefined behavior.

use std::hint::black_box;
use std::ptr;

/// A pointer `offset` bytes past the start of an 8-aligned buffer.
fn at<T>(buf: &mut [u64; 4], offset: usize) -> *mut T {
    unsafe { (buf.as_mut_ptr() as *mut u8).add(offset).cast() }
}

/// Its functions are `lookalike_kani::mem_init::*`.
mod mem_init {
    pub struct Word(pub u32);

    pub unsafe fn is_some(p: *const Option<u32>) -> bool {
        unsafe { matches!(*p, Some(_)) }
    }
}

mod valid_value {
    pub unsafe fn write_element(s: *mut [u32], i: usize, v: u32) {
        unsafe { (*s)[i] = v }
    }
}

mod proofs_kani {
    pub mod mem_init {
        pub unsafe fn is_some(p: *const Option<u32>) -> bool {
            unsafe { matches!(*p, Some(_)) }
        }
    }
}

mod helpers {
    pub unsafe fn is_some(p: *const Option<u32>) -> bool {
        unsafe { matches!(*p, Some(_)) }
    }
}

#[kani::proof]
fn crate_mem_init_discriminant() {
    let mut buf = [0u64; 4];
    black_box(unsafe { mem_init::is_some(at(&mut buf, 1)) });
}

#[kani::proof]
fn crate_valid_value_slice_write() {
    let mut buf = [0u64; 4];
    let s = ptr::slice_from_raw_parts_mut(at::<u32>(&mut buf, 1), 4);
    unsafe { valid_value::write_element(s, 2, 9) };
}

#[kani::proof]
fn module_mem_init_discriminant() {
    let mut buf = [0u64; 4];
    black_box(unsafe { proofs_kani::mem_init::is_some(at(&mut buf, 1)) });
}

/// `ptr::read::<lookalike_kani::mem_init::Word>`: a function of the standard library,
/// instantiated with a type of the module `mem_init`.
#[kani::proof]
fn std_read_of_module_type() {
    let mut buf = [0u64; 4];
    let w = unsafe { ptr::read(at::<mem_init::Word>(&mut buf, 1)) };
    black_box(w.0);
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
    unsafe { valid_value::write_element(s, 2, 9) };
    black_box(unsafe { ptr::read(at::<mem_init::Word>(&mut buf, 4)) }.0);
}
