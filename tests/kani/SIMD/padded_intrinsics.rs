// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Check SIMD intrinsics on vectors whose layout is padded (see `padded_layout.rs`), and on
//! vectors of other element types and lane counts, padded and not.
#![feature(repr_simd, core_intrinsics)]
#![allow(non_camel_case_types)]

use std::intrinsics::simd::*;
use std::mem::size_of;

macro_rules! simd_type {
    ($name:ident, $elem:ty, $lanes:literal) => {
        #[repr(simd)]
        #[derive(Clone, Copy)]
        pub struct $name([$elem; $lanes]);
        impl $name {
            fn lanes(&self) -> [$elem; $lanes] {
                unsafe { *(self as *const Self as *const [$elem; $lanes]) }
            }
        }
    };
}

simd_type!(u8x10, u8, 10);
simd_type!(i8x10, i8, 10);
simd_type!(u8x3, u8, 3);
simd_type!(f32x3, f32, 3);
simd_type!(i32x3, i32, 3);
simd_type!(u16x5, u16, 5);
simd_type!(i64x3, i64, 3);
simd_type!(u32x4, u32, 4);
simd_type!(u8x16, u8, 16);

#[repr(simd)]
struct SimdShuffleIdx<const LEN: usize>([u32; LEN]);

#[kani::proof]
fn sizes() {
    assert_eq!(size_of::<u8x10>(), 16);
    assert_eq!(size_of::<u8x3>(), 4);
    assert_eq!(size_of::<f32x3>(), 16);
    assert_eq!(size_of::<u16x5>(), 16);
    assert_eq!(size_of::<i64x3>(), 32);
    assert_eq!(size_of::<u32x4>(), 16);
    assert_eq!(size_of::<u8x16>(), 16);
}

#[kani::proof]
fn arithmetic() {
    let a = u8x10([1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
    let b = u8x10([10; 10]);
    let sum = unsafe { simd_add(a, b) };
    assert_eq!(sum.lanes(), [11, 12, 13, 14, 15, 16, 17, 18, 19, 20]);
    let diff = unsafe { simd_sub(b, a) };
    assert_eq!(diff.lanes(), [9, 8, 7, 6, 5, 4, 3, 2, 1, 0]);
    let x = u16x5([kani::any_where(|v| *v < 100), 2, 3, 4, 5]);
    let prod = unsafe { simd_mul(x, u16x5([3; 5])) };
    assert_eq!(prod.lanes()[0], x.lanes()[0] * 3);
    assert_eq!(prod.lanes()[4], 15);
    let f = unsafe { simd_add(f32x3([1.0, 2.0, 3.0]), f32x3([0.5; 3])) };
    assert_eq!(f.lanes(), [1.5, 2.5, 3.5]);
    let w = unsafe { simd_xor(i64x3([1, 2, 3]), i64x3([3, 3, 3])) };
    assert_eq!(w.lanes(), [2, 1, 0]);
    let q = unsafe { simd_div(u8x3([9, 8, 7]), u8x3([3, 2, 7])) };
    assert_eq!(q.lanes(), [3, 4, 1]);
    let s = unsafe { simd_shl(u16x5([1; 5]), u16x5([0, 1, 2, 3, 4])) };
    assert_eq!(s.lanes(), [1, 2, 4, 8, 16]);
}

#[kani::proof]
fn comparisons() {
    let a = u8x10([1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
    let b = u8x10([5; 10]);
    let lt: i8x10 = unsafe { simd_lt(a, b) };
    assert_eq!(lt.lanes(), [-1, -1, -1, -1, 0, 0, 0, 0, 0, 0]);
    let eq: i8x10 = unsafe { simd_eq(a, a) };
    assert_eq!(eq.lanes(), [-1; 10]);
    assert!(unsafe { simd_reduce_all(eq) });
    let ge: i32x3 = unsafe { simd_ge(f32x3([1.0, 2.0, 3.0]), f32x3([2.0; 3])) };
    assert_eq!(ge.lanes(), [0, -1, -1]);
}

#[kani::proof]
fn shuffles() {
    let a = u8x10([0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
    let b = u8x10([10, 11, 12, 13, 14, 15, 16, 17, 18, 19]);
    const PICK: SimdShuffleIdx<3> = SimdShuffleIdx([9, 10, 19]);
    let picked: u8x3 = unsafe { simd_shuffle(a, b, PICK) };
    assert_eq!(picked.lanes(), [9, 10, 19]);
    const REVERSE: SimdShuffleIdx<10> = SimdShuffleIdx([9, 8, 7, 6, 5, 4, 3, 2, 1, 0]);
    let reversed: u8x10 = unsafe { simd_shuffle(a, b, REVERSE) };
    assert_eq!(reversed.lanes(), [9, 8, 7, 6, 5, 4, 3, 2, 1, 0]);
}

#[kani::proof]
fn extract_insert_reduce_splat() {
    let a = u8x10([0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
    let last: u8 = unsafe { simd_extract(a, 9) };
    assert_eq!(last, 9);
    let b = unsafe { simd_insert(a, 9, 42u8) };
    assert_eq!(b.lanes(), [0, 1, 2, 3, 4, 5, 6, 7, 8, 42]);
    let max: u8 = unsafe { simd_reduce_max(b) };
    assert_eq!(max, 42);
    let min: u16 = unsafe { simd_reduce_min(u16x5([7, 3, 9, 4, 5])) };
    assert_eq!(min, 3);
    let splat: u8x10 = unsafe { simd_splat(7u8) };
    assert_eq!(splat.lanes(), [7; 10]);
}

#[kani::proof]
fn unpadded_vectors() {
    let a = u32x4([1, 2, 3, 4]);
    let s = unsafe { simd_add(a, a) };
    assert_eq!(s.lanes(), [2, 4, 6, 8]);
    let b = u8x16([1; 16]);
    let t: u8 = unsafe { simd_extract(b, 15) };
    assert_eq!(t, 1);
}

/// Results of intrinsics are stored in memory with the layout: in an array, the second result
/// starts 16 bytes after the first.
#[kani::proof]
fn results_in_memory() {
    let a = u8x10([1; 10]);
    let results = [unsafe { simd_add(a, a) }, unsafe { simd_mul(a, u8x10([3; 10])) }];
    let second = unsafe { &*((&raw const results).cast::<u8>().add(16).cast::<u8x10>()) };
    assert_eq!(second.lanes(), [3; 10]);
}
