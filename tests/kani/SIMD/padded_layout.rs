// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! rustc pads a SIMD vector whose lanes do not fill a power of two of bytes: 10 lanes of `u8`
//! take 16 bytes, 3 lanes of `f32` take 16 and 3 lanes of `u8` take 4. Check that Kani gives such
//! a vector the size of its layout wherever it is in memory: the stride of an array of vectors,
//! the offsets of the fields after a vector, alignment, `size_of_val`, a reborrow through a raw
//! pointer, a coercion to a trait object and transmutes to and from bytes.
#![feature(repr_simd)]
#![allow(non_camel_case_types)]

use std::mem::{MaybeUninit, align_of, offset_of, size_of, size_of_val, transmute};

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
simd_type!(f32x3, f32, 3);
simd_type!(u8x3, u8, 3);
simd_type!(i64x3, i64, 3);
simd_type!(u32x4, u32, 4);

/// The distance in bytes between two consecutive elements of an array of `T`.
fn stride<T: Copy>(value: T) -> usize {
    let array = [value, value];
    (&raw const array[1]) as usize - (&raw const array[0]) as usize
}

#[kani::proof]
fn array_strides() {
    assert_eq!(stride(u8x10([1; 10])), 16);
    assert_eq!(stride(f32x3([1.0; 3])), 16);
    assert_eq!(stride(u8x3([1; 3])), 4);
    assert_eq!(stride(i64x3([1; 3])), 32);
    assert_eq!(stride(u32x4([1; 4])), 16);
    let array = [u8x10([1; 10]), u8x10([2; 10]), u8x10([3; 10])];
    assert_eq!(size_of_val(&array), 3 * size_of::<u8x10>());
}

/// Kani used to model the vector without its padding, with a stride of 10 bytes.
#[kani::proof]
#[kani::should_panic]
fn array_stride_is_not_the_lanes_size() {
    assert_eq!(stride(u8x10([1; 10])), 10);
}

pub struct Mixed {
    v: u8x10,
    x: u32,
    w: f32x3,
    y: u64,
}

#[kani::proof]
fn field_offsets_and_alignment() {
    let m = Mixed { v: u8x10([1; 10]), x: 7, w: f32x3([2.0; 3]), y: 9 };
    let base = (&raw const m) as usize;
    assert_eq!((&raw const m.x) as usize - base, offset_of!(Mixed, x));
    assert_eq!((&raw const m.w) as usize - base, offset_of!(Mixed, w));
    assert_eq!((&raw const m.y) as usize - base, offset_of!(Mixed, y));
    assert_eq!((&raw const m.x) as usize % align_of::<u32>(), 0);
    assert_eq!((&raw const m.w) as usize % align_of::<f32x3>(), 0);
    assert_eq!((&raw const m.y) as usize % align_of::<u64>(), 0);
    assert_eq!(size_of_val(&m), size_of::<Mixed>());
    assert_eq!((m.v.lanes()[9], m.x, m.w.lanes()[2], m.y), (1, 7, 2.0, 9));
}

#[kani::proof]
fn iterate_array() {
    let lanes: [u8; 10] = kani::any();
    let array = [u8x10([1; 10]), u8x10(lanes), u8x10([3; 10])];
    let mut sum = 0u32;
    for v in array.iter() {
        sum += v.lanes()[0] as u32;
    }
    assert_eq!(sum, 4 + lanes[0] as u32);
    assert_eq!(array.iter().nth(1).unwrap().lanes(), lanes);
    assert_eq!(array[1..].len(), 2);
}

#[kani::proof]
fn reborrow_raw_pointer() {
    let v = u8x10([4; 10]);
    let p: *const u8x10 = &v;
    let r: &u8x10 = unsafe { &*p };
    assert_eq!(r.lanes(), [4; 10]);
    let array = [u8x10([1; 10]), u8x10([5; 10])];
    let q: *const u8x10 = array.as_ptr().wrapping_add(1);
    assert_eq!(unsafe { &*q }.lanes(), [5; 10]);
}

trait FirstLane {
    fn first_lane(&self) -> u8;
}

impl FirstLane for u8x10 {
    fn first_lane(&self) -> u8 {
        self.lanes()[0]
    }
}

#[kani::proof]
fn coerce_to_trait_object() {
    let v = u8x10([3; 10]);
    let d: &dyn FirstLane = &v;
    assert_eq!(d.first_lane(), 3);
    assert_eq!(size_of_val(d), 16);
    let b: Box<dyn FirstLane> = Box::new(u8x10([6; 10]));
    assert_eq!(b.first_lane(), 6);
}

#[kani::proof]
fn transmute_from_bytes() {
    let bytes: [u8; 16] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
    let v: u8x10 = unsafe { transmute(bytes) };
    assert_eq!(v.lanes(), [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
}

#[kani::proof]
fn transmute_to_bytes() {
    let v = u8x10([0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
    // The padding bytes are not initialized, so read the bytes as `MaybeUninit`.
    let bytes: [MaybeUninit<u8>; 16] = unsafe { transmute(v) };
    for i in 0..10 {
        assert_eq!(unsafe { bytes[i].assume_init() }, i as u8);
    }
}
