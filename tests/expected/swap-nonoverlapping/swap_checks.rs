// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! `ptr::swap_nonoverlapping` requires both pointers to be aligned, and non-null unless no byte is
//! swapped, and the two regions not to overlap. The standard library checks this only with its UB
//! checks, which Kani turns off, and then swaps the values byte by byte, which needs no alignment.
//! `typed_swap_nonoverlapping` swaps through it. Miri reports each harness as undefined behavior
//! (the standard library's "unsafe precondition(s) violated", or a misaligned access).

#![feature(core_intrinsics)]
#![allow(internal_features)]

use std::intrinsics::typed_swap_nonoverlapping;
use std::ptr;

/// A pointer one byte past the start of an 8-aligned buffer: misaligned for any type whose
/// alignment is more than 1.
fn misaligned<T>(buf: &mut [u64; 4]) -> *mut T {
    unsafe { (buf.as_mut_ptr() as *mut u8).add(1).cast() }
}

#[kani::proof]
fn misaligned_first() {
    let mut buf = [0u64; 4];
    let mut x = 5u32;
    unsafe { ptr::swap_nonoverlapping(misaligned::<u32>(&mut buf), &mut x, 1) };
}

#[kani::proof]
fn misaligned_second() {
    let mut buf = [0u64; 4];
    let mut x = 5u16;
    unsafe { ptr::swap_nonoverlapping(&mut x, misaligned::<u16>(&mut buf), 1) };
}

/// The alignment of a zero-sized type still applies.
#[kani::proof]
fn misaligned_zero_sized() {
    let mut buf = [0u64; 4];
    let mut z = [0u32; 0];
    unsafe { ptr::swap_nonoverlapping(misaligned::<[u32; 0]>(&mut buf), &mut z, 3) };
}

#[kani::proof]
fn overlapping_regions() {
    let mut a = [1u32, 2, 3];
    let p = a.as_mut_ptr();
    unsafe { ptr::swap_nonoverlapping(p, p.add(1), 2) };
}

#[kani::proof]
fn null_pointer() {
    let mut x = 5u64;
    let null = std::hint::black_box(ptr::null_mut());
    unsafe { ptr::swap_nonoverlapping(null, &mut x, 1) };
}

#[kani::proof]
fn size_overflows() {
    let mut a = 1u32;
    let mut b = 2u32;
    unsafe { ptr::swap_nonoverlapping(&mut a, &mut b, usize::MAX) };
}

#[kani::proof]
fn typed_swap_misaligned() {
    let mut buf = [0u64; 4];
    let mut x = 5i32;
    unsafe { typed_swap_nonoverlapping(misaligned::<i32>(&mut buf), &mut x) };
}

#[kani::proof]
fn typed_swap_same_pointer() {
    let mut x = 5u32;
    let p = &raw mut x;
    unsafe { typed_swap_nonoverlapping(p, p) };
}
