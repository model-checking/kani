// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! `let _ = *arg;` for valid references to a `#[repr(simd)]` vector whose size rustc rounds up, to
//! 16 bytes for 10 `u8` lanes. Kani models the vector with its 10 lanes only, so the check covers
//! those bytes. Miri accepts all of these harnesses.

#![feature(repr_simd)]

#[repr(simd)]
struct CustomSimd<T, const LANES: usize>([T; LANES]);

#[inline(never)]
fn mention(arg: &CustomSimd<u8, 10>) {
    let _ = *arg;
}

#[inline(never)]
fn mention_array(arg: &[CustomSimd<u8, 10>; 2]) {
    let _ = *arg;
}

#[inline(never)]
fn mention_slice(arg: &[CustomSimd<u8, 10>]) {
    let _ = *arg;
}

#[kani::proof]
fn local_vector() {
    let v = CustomSimd([0u8; 10]);
    mention(&v);
}

#[kani::proof]
fn boxed_vector() {
    let b = Box::new(CustomSimd([1u8; 10]));
    mention(&b);
}

#[kani::proof]
fn array_and_slice_of_vectors() {
    let a = [CustomSimd([2u8; 10]), CustomSimd([3u8; 10])];
    mention_array(&a);
    mention_slice(&a);
}
