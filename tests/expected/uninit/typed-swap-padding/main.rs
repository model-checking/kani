// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks

//! `mem::swap` is a typed swap: the bytes that are padding in every field of a union, or in a
//! struct, are uninitialized afterwards, even if they were initialized before. An untyped swap
//! keeps them. The `_ub` harnesses read such a byte and must be reported; the `_ok` harnesses
//! must verify. See <https://github.com/model-checking/kani/issues/5367>.

#![feature(core_intrinsics)]

use std::mem::MaybeUninit;

#[repr(C)]
#[derive(Clone, Copy)]
struct Padded {
    a: u8,
    // one byte of padding at offset 1
    b: u16,
}

union WithPadding {
    unit: (),
    padded: Padded,
}

#[kani::proof]
fn swap_union_ub() {
    let mut x = WithPadding { unit: () };
    let mut y = WithPadding { unit: () };
    unsafe { (&raw mut x).cast::<u8>().write_bytes(0xff, 4) };
    std::mem::swap(&mut x, &mut y);
    let _padding = unsafe { *(&raw const y).cast::<u8>().add(1) };
}

#[kani::proof]
fn swap_maybe_uninit_ub() {
    let mut x = MaybeUninit::<Padded>::uninit();
    let mut y = MaybeUninit::<Padded>::uninit();
    unsafe { x.as_mut_ptr().cast::<u8>().write_bytes(0xff, 4) };
    std::mem::swap(&mut x, &mut y);
    let _padding = unsafe { *y.as_ptr().cast::<u8>().add(1) };
}

/// Unions nested in an array. The value moves to the left place, whose padding is read.
#[kani::proof]
fn swap_nested_union_ub() {
    let mut x = [MaybeUninit::<Padded>::uninit(); 2];
    let mut y = [MaybeUninit::<Padded>::uninit(); 2];
    unsafe { (&raw mut y).cast::<u8>().write_bytes(0xff, 8) };
    std::mem::swap(&mut x, &mut y);
    let _padding = unsafe { *(&raw const x).cast::<u8>().add(5) };
}

/// The pointers are created first: when a program creates a pointer to a struct, Kani marks the
/// struct's padding as uninitialized.
#[kani::proof]
fn swap_struct_ub() {
    let mut x = Padded { a: 1, b: 2 };
    let mut y = Padded { a: 3, b: 4 };
    let (p, q) = (&raw mut x, &raw mut y);
    unsafe {
        p.cast::<u8>().write_bytes(0xff, 4);
        std::intrinsics::typed_swap_nonoverlapping(p, q);
        let _padding = *q.cast::<u8>().add(1);
    }
}

#[kani::proof]
fn swap_untyped_ok() {
    let mut x = WithPadding { unit: () };
    let mut y = WithPadding { unit: () };
    unsafe { (&raw mut x).cast::<u8>().write_bytes(0xff, 4) };
    unsafe { std::ptr::swap_nonoverlapping(&raw mut x, &raw mut y, 1) };
    assert_eq!(unsafe { *(&raw const y).cast::<u8>().add(1) }, 0xff);
}

#[repr(C)]
struct Nested {
    a: u8,
    // one byte of padding at offset 1
    b: [MaybeUninit<u16>; 2],
    c: Result<u8, i8>,
}

/// The bytes that are not padding are kept, also those of nested unions and enums.
#[kani::proof]
fn swap_data_ok() {
    let mut x = MaybeUninit::<Nested>::uninit();
    let mut y = MaybeUninit::<Nested>::uninit();
    unsafe { x.as_mut_ptr().cast::<u8>().write_bytes(1, 8) };
    unsafe { y.as_mut_ptr().cast::<u8>().write_bytes(2, 8) };
    std::mem::swap(&mut x, &mut y);
    let (p, q) = (x.as_ptr().cast::<u8>(), y.as_ptr().cast::<u8>());
    assert_eq!(unsafe { (*p, *p.add(2).cast::<[u8; 6]>()) }, (2, [2; 6]));
    assert_eq!(unsafe { (*q, *q.add(2).cast::<[u8; 6]>()) }, (1, [1; 6]));
}
