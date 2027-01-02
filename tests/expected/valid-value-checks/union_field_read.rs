// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zvalid-value-checks
//! Regression tests for issue #5381: reading invalid values from union fields (directly,
//! through a reference, inside a struct, or through `ManuallyDrop` fields such as `bool`,
//! `char`, and `NonZeroU8`) must fail `-Z valid-value-checks`.

extern crate kani;

use std::mem::ManuallyDrop;
use std::num::NonZeroU8;

union BoolUnion {
    a: u8,
    b: bool,
}

union CharUnion {
    a: u32,
    c: char,
}

union ManDropUnion {
    a: u8,
    b: ManuallyDrop<bool>,
}

union NonZeroUnion {
    a: u8,
    nz: ManuallyDrop<NonZeroU8>,
}

struct Wrapper {
    u: BoolUnion,
}

#[kani::proof]
fn direct_union_field_read_invalid_bool() {
    let u = BoolUnion { a: std::hint::black_box(2u8) };
    let x: bool = unsafe { u.b };
    std::hint::black_box(x);
}

#[kani::proof]
fn ref_union_field_read_invalid_bool() {
    let u = BoolUnion { a: std::hint::black_box(2u8) };
    let r: &BoolUnion = &u;
    let x: bool = unsafe { r.b };
    std::hint::black_box(x);
}

#[kani::proof]
fn nested_union_field_read_invalid_bool() {
    let w = Wrapper { u: BoolUnion { a: std::hint::black_box(2u8) } };
    let x: bool = unsafe { w.u.b };
    std::hint::black_box(x);
}

#[kani::proof]
fn union_field_read_invalid_char() {
    let u = CharUnion { a: std::hint::black_box(0xD800u32) };
    let c: char = unsafe { u.c };
    std::hint::black_box(c);
}

#[kani::proof]
fn union_manually_drop_read_invalid_bool() {
    let u = ManDropUnion { a: std::hint::black_box(2u8) };
    let x: bool = unsafe { *u.b };
    std::hint::black_box(x);
}

#[kani::proof]
fn union_manually_drop_read_invalid_nonzero() {
    let u = NonZeroUnion { a: std::hint::black_box(0u8) };
    let nz: NonZeroU8 = unsafe { *u.nz };
    std::hint::black_box(nz);
}
