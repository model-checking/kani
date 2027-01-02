// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! Check the reference arguments of calls replaced by their contracts when the pointee holds a
//! SIMD vector with a padded layout. The layout of 10 lanes of `u8` takes 16 bytes, but Kani
//! models the vector without its padding, in 10 bytes, so a local vector only holds those. A
//! valid reference verifies and a dangling one fails. The values are locals rather than
//! constants, which Kani stores with the bytes of their layout. A reference that Kani cannot check is
//! reported as unsupported: one to a value that follows such a vector in memory, which Kani places
//! at another offset than the layout, and one to a value with an unsized tail of such vectors.

#![feature(repr_simd)]

use std::mem::transmute;

#[repr(simd)]
#[derive(Clone, Copy)]
pub struct U8x10([u8; 10]);

fn lane0_of(v: &U8x10) -> u8 {
    unsafe { *(v as *const U8x10 as *const u8) }
}

/// The address of a local whose lifetime ended.
fn dead<T>(value: T) -> *const T {
    let local = value;
    &raw const local
}

#[kani::ensures(|_| true)]
fn lane0(v: &U8x10) -> u8 {
    lane0_of(v)
}

#[kani::proof_for_contract(lane0)]
fn check_lane0() {
    lane0(&U8x10(kani::any()));
}

#[kani::proof]
#[kani::stub_verified(lane0)]
fn simd_value() {
    let v = U8x10([1; 10]);
    lane0(&v);
}

#[kani::proof]
#[kani::stub_verified(lane0)]
fn simd_on_heap() {
    let v = Box::new(U8x10([1; 10]));
    lane0(&v);
}

#[kani::proof]
#[kani::stub_verified(lane0)]
fn first_element() {
    let array = [U8x10([1; 10]), U8x10([2; 10])];
    lane0(&array[0]);
}

#[kani::proof]
#[kani::stub_verified(lane0)]
fn second_element() {
    let array = [U8x10([1; 10]), U8x10([2; 10])];
    lane0(&array[1]);
}

#[kani::proof]
#[kani::stub_verified(lane0)]
fn dangling_simd() {
    let v: &U8x10 = unsafe { transmute(dead(U8x10([1; 10]))) };
    lane0(v);
}

/// A generic vector with a method that takes `&self`.
#[repr(simd)]
#[derive(Copy)]
pub struct CustomSimd<T, const LANES: usize>([T; LANES]);

impl<T: Copy, const LANES: usize> Clone for CustomSimd<T, LANES> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Copy, const LANES: usize> CustomSimd<T, LANES> {
    #[kani::requires(LANES > 0)]
    #[kani::ensures(|_| true)]
    fn first(&self) -> T {
        unsafe { *(self as *const Self as *const T) }
    }
}

#[kani::proof_for_contract(CustomSimd::first)]
fn check_first() {
    CustomSimd::<u8, 10>(kani::any()).first();
}

#[kani::proof]
#[kani::stub_verified(CustomSimd::first)]
fn simd_receiver() {
    let v = CustomSimd([0u8; 10]);
    v.first();
}

pub struct WithTag {
    v: U8x10,
    tag: u8,
}

#[kani::ensures(|_| true)]
fn tag_of(s: &WithTag) -> u8 {
    s.tag
}

#[kani::proof_for_contract(tag_of)]
fn check_tag_of() {
    tag_of(&WithTag { v: U8x10(kani::any()), tag: kani::any() });
}

#[kani::proof]
#[kani::stub_verified(tag_of)]
fn struct_with_simd() {
    let s = WithTag { v: U8x10([1; 10]), tag: 2 };
    tag_of(&s);
}

#[kani::proof]
#[kani::stub_verified(tag_of)]
fn dangling_struct_with_simd() {
    let s: &WithTag = unsafe { transmute(dead(WithTag { v: U8x10([1; 10]), tag: 2 })) };
    tag_of(s);
}

#[kani::proof]
#[kani::stub_verified(lane0)]
fn simd_field() {
    let s = WithTag { v: U8x10([1; 10]), tag: 2 };
    lane0(&s.v);
}

#[repr(transparent)]
pub struct Wrapper(U8x10);

#[kani::ensures(|_| true)]
fn wrapper_lane0(w: &Wrapper) -> u8 {
    lane0_of(&w.0)
}

#[kani::proof_for_contract(wrapper_lane0)]
fn check_wrapper_lane0() {
    wrapper_lane0(&Wrapper(U8x10(kani::any())));
}

#[kani::proof]
#[kani::stub_verified(wrapper_lane0)]
fn transparent_wrapper() {
    let w = Wrapper(U8x10([1; 10]));
    wrapper_lane0(&w);
}

#[kani::ensures(|_| true)]
fn last_lane0(a: &[U8x10; 2]) -> u8 {
    lane0_of(&a[1])
}

#[kani::proof_for_contract(last_lane0)]
fn check_last_lane0() {
    last_lane0(&[U8x10(kani::any()), U8x10(kani::any())]);
}

#[kani::proof]
#[kani::stub_verified(last_lane0)]
fn array_of_simd() {
    let array = [U8x10([1; 10]), U8x10([2; 10])];
    last_lane0(&array);
}

#[kani::requires(s.len() < 4)]
#[kani::ensures(|n| *n < 4)]
fn count(s: &[U8x10]) -> usize {
    s.len()
}

#[kani::proof_for_contract(count)]
fn check_count() {
    let array = [U8x10(kani::any()), U8x10(kani::any()), U8x10(kani::any())];
    count(&array);
}

#[kani::proof]
#[kani::stub_verified(count)]
fn slice_of_simd() {
    let array = [U8x10([1; 10]), U8x10([2; 10])];
    count(&array);
    count(&[]);
}

#[kani::proof]
#[kani::stub_verified(count)]
fn dangling_slice_of_simd() {
    let array = dead([U8x10([1; 10]), U8x10([2; 10])]);
    let s: &[U8x10] =
        unsafe { transmute(std::ptr::slice_from_raw_parts(array.cast::<U8x10>(), 2)) };
    count(s);
}

pub struct Tail<T: ?Sized> {
    tag: u8,
    data: T,
}

#[kani::ensures(|_| true)]
fn tail_tag(t: &Tail<[U8x10]>) -> u8 {
    t.tag
}

#[kani::proof_for_contract(tail_tag)]
fn check_tail_tag() {
    let t = Tail { tag: kani::any(), data: [U8x10(kani::any())] };
    tail_tag(&t);
}

#[kani::proof]
#[kani::stub_verified(tail_tag)]
fn unsized_tail_of_simd() {
    let t = Tail { tag: 1, data: [U8x10([1; 10])] };
    tail_tag(&t);
}
