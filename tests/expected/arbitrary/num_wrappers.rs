// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
//
//! Check that `kani::any()` can generate `Saturating<T>` and `Wrapping<T>` values, that those
//! values can reach the extremes of the inner type, and that they can be used inside other
//! `Arbitrary` types.

use std::num::{Saturating, Wrapping};

#[kani::proof]
fn check_saturating_unsigned() {
    let x: Saturating<u8> = kani::any();
    let y: Saturating<u8> = kani::any();
    kani::cover!(x.0 == u8::MIN, "Saturating<u8> MIN");
    kani::cover!(x.0 == u8::MAX, "Saturating<u8> MAX");
    kani::cover!(x.0.checked_add(y.0).is_none(), "Saturating<u8> addition saturates");
}

#[kani::proof]
fn check_saturating_signed() {
    let x: Saturating<i32> = kani::any();
    let y: Saturating<i32> = kani::any();
    kani::cover!(x.0 == i32::MIN, "Saturating<i32> MIN");
    kani::cover!(x.0 == i32::MAX, "Saturating<i32> MAX");
    kani::cover!(x.0.checked_sub(y.0).is_none(), "Saturating<i32> subtraction saturates");
}

#[kani::proof]
fn check_wrapping_unsigned() {
    let x: Wrapping<u8> = kani::any();
    let y: Wrapping<u8> = kani::any();
    kani::cover!(x.0 == u8::MIN, "Wrapping<u8> MIN");
    kani::cover!(x.0 == u8::MAX, "Wrapping<u8> MAX");
    kani::cover!(x.0.checked_add(y.0).is_none(), "Wrapping<u8> addition wraps");
}

#[kani::proof]
fn check_wrapping_signed() {
    let x: Wrapping<i64> = kani::any();
    kani::cover!(x.0 == i64::MIN, "Wrapping<i64> MIN");
    kani::cover!(x.0 == i64::MAX, "Wrapping<i64> MAX");
}

/// The implementations are generic over any `T: Arbitrary`, not just integers.
#[kani::proof]
fn check_non_integer() {
    let x: Wrapping<bool> = kani::any();
    let y: Saturating<char> = kani::any();
    kani::cover!(!x.0, "Wrapping<bool> false");
    kani::cover!(x.0, "Wrapping<bool> true");
    kani::cover!(y.0 == char::MAX, "Saturating<char> MAX");
}

#[kani::proof]
fn check_nested() {
    let arr: [Wrapping<u16>; 3] = kani::any();
    let opt: Option<Saturating<i8>> = kani::any();
    kani::cover!(arr[0].0 == u16::MIN && arr[2].0 == u16::MAX, "[Wrapping<u16>; 3] distinct");
    kani::cover!(opt.is_none(), "Option<Saturating<i8>> None");
    kani::cover!(opt == Some(Saturating(i8::MAX)), "Option<Saturating<i8>> Some(MAX)");
}
