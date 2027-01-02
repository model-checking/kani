// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Swaps that meet the safety conditions of `ptr::swap_nonoverlapping`, which Kani checks: they
//! must verify. Miri accepts each harness.

#![feature(core_intrinsics)]
#![allow(internal_features)]

use std::intrinsics::typed_swap_nonoverlapping;
use std::ptr::{self, NonNull};

#[kani::proof]
fn swap_adjacent_regions() {
    let mut a = [1u32, 2, 3, 4];
    let p = a.as_mut_ptr();
    unsafe { ptr::swap_nonoverlapping(p, p.add(2), 2) };
    assert_eq!(a, [3, 4, 1, 2]);
}

#[kani::proof]
fn swap_two_values() {
    let mut x = 7u64;
    let mut y = 9u64;
    unsafe { ptr::swap_nonoverlapping(&mut x, &mut y, 1) };
    assert!(x == 9 && y == 7);
}

/// No byte is swapped: the pointers may be null.
#[kani::proof]
fn swap_nothing_through_null() {
    let null = std::hint::black_box(ptr::null_mut::<u32>());
    unsafe { ptr::swap_nonoverlapping(null, null, 0) };
}

/// A zero-sized type swaps no byte: dangling, aligned pointers are enough.
#[kani::proof]
fn swap_zero_sized() {
    let p = NonNull::<[u64; 0]>::dangling().as_ptr();
    unsafe { ptr::swap_nonoverlapping(p, p, 4) };
}

#[kani::proof]
fn typed_swap_and_mem_swap() {
    let mut x = 1i16;
    let mut y = 2i16;
    unsafe { typed_swap_nonoverlapping(&mut x, &mut y) };
    assert!(x == 2 && y == 1);
    std::mem::swap(&mut x, &mut y);
    assert!(x == 1 && y == 2);
}

#[kani::proof]
fn swap_slices() {
    let mut a = [1u8, 2, 3];
    let mut b = [4u8, 5, 6];
    a.swap_with_slice(&mut b);
    assert_eq!(a, [4, 5, 6]);
    assert_eq!(b, [1, 2, 3]);
}
