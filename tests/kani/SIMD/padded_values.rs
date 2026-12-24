// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Check vectors whose layout is padded (see `padded_layout.rs`) in more kinds of values: a vector
//! of pointers, an `Option` of a vector, a static, a constant and a promoted constant, and a vector
//! of 17 lanes of `u8`, which takes 32 bytes.
#![feature(repr_simd, core_intrinsics)]
#![allow(non_camel_case_types)]
use std::intrinsics::simd::simd_extract;
use std::mem::size_of;

#[repr(simd)]
#[derive(Clone, Copy)]
pub struct u8x10([u8; 10]);

#[repr(simd)]
#[derive(Clone, Copy)]
pub struct ptrx3([*const u8; 3]);

#[repr(simd)]
#[derive(Clone, Copy)]
pub struct u8x17([u8; 17]);

fn lanes(v: &u8x10) -> [u8; 10] {
    unsafe { *(v as *const u8x10 as *const [u8; 10]) }
}

static STATIC_V: u8x10 = u8x10([7; 10]);
const CONST_V: u8x10 = u8x10([8; 10]);

#[kani::proof]
fn pointer_lanes() {
    let x = [1u8, 2, 3];
    let v = ptrx3([&x[0], &x[1], &x[2]]);
    assert_eq!(size_of::<ptrx3>(), 32);
    let p: *const u8 = unsafe { simd_extract(v, 2) };
    assert_eq!(unsafe { *p }, 3);
    let a = [v, v];
    let stride = (&raw const a[1]) as usize - (&raw const a[0]) as usize;
    assert_eq!(stride, 32);
}

#[kani::proof]
fn option_of_vector() {
    assert_eq!(size_of::<Option<u8x10>>(), 32);
    let o = Some(u8x10([3; 10]));
    match &o {
        Some(v) => assert_eq!(lanes(v), [3; 10]),
        None => unreachable!(),
    }
}

#[kani::proof]
fn static_and_const() {
    assert_eq!(lanes(&STATIC_V), [7; 10]);
    assert_eq!(lanes(&CONST_V), [8; 10]);
    let r: &'static u8x10 = &u8x10([9; 10]);
    assert_eq!(lanes(r), [9; 10]);
}

#[kani::proof]
fn larger_vector() {
    assert_eq!(size_of::<u8x17>(), 32);
    let a = [u8x17([1; 17]), u8x17([2; 17])];
    let stride = (&raw const a[1]) as usize - (&raw const a[0]) as usize;
    assert_eq!(stride, 32);
    let last: u8 = unsafe { simd_extract(a[1], 16) };
    assert_eq!(last, 2);
}

