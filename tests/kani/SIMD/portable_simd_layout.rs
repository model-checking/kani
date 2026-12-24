// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! `std::simd::Simd` is `#[repr(simd, packed)]`, so a vector whose lane count is not a power of two
//! has no padding. Check that its layout and operations are unchanged by the padding of the
//! vectors that are not packed (see `padded_layout.rs`).
#![feature(portable_simd)]

use std::mem::size_of;
use std::simd::Simd;

fn stride<T: Copy>(value: T) -> usize {
    let array = [value, value];
    (&raw const array[1]) as usize - (&raw const array[0]) as usize
}

#[kani::proof]
fn packed_layouts() {
    assert_eq!(size_of::<Simd<u8, 10>>(), 10);
    assert_eq!(size_of::<Simd<f32, 3>>(), 12);
    assert_eq!(size_of::<Simd<u8, 16>>(), 16);
    assert_eq!(stride(Simd::<u8, 10>::splat(1)), 10);
    assert_eq!(stride(Simd::<f32, 3>::splat(1.0)), 12);
}

#[kani::proof]
fn packed_operations() {
    let lanes: [u8; 10] = kani::any();
    kani::assume(lanes.iter().all(|l| *l < 100));
    let a = Simd::from_array(lanes);
    let sum = a + Simd::splat(1);
    let i: usize = kani::any_where(|i| *i < 10);
    assert_eq!(sum[i], lanes[i] + 1);
    let v = [Simd::<f32, 3>::from_array([1.0, 2.0, 3.0]), Simd::splat(4.0)];
    assert_eq!((v[0] + v[1]).to_array(), [5.0, 6.0, 7.0]);
}
