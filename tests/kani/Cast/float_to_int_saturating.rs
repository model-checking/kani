// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

#![feature(f128)]
#![feature(f16)]

//! Regression test for float-to-int saturating cast (GitHub issue #4536).
//! Since Rust 1.45, `as` performs saturating casts from float to int.

// Test case from issue #4536
#[kani::proof]
fn check_issue_4536_f32_to_u8() {
    let x: f32 = 300.0;
    let y: u8 = x as u8;
    assert!(y == 255); // Should saturate to u8::MAX
}

// f32 saturating casts
#[kani::proof]
fn check_f32_to_u8_above_max() {
    let y: u8 = 300.0f32 as u8;
    assert!(y == u8::MAX);
}

#[kani::proof]
fn check_f32_to_u8_below_min() {
    let y: u8 = (-10.0f32) as u8;
    assert!(y == 0);
}

#[kani::proof]
fn check_f32_to_u8_nan() {
    let y: u8 = f32::NAN as u8;
    assert!(y == 0);
}

#[kani::proof]
fn check_f32_to_u8_infinity() {
    let y: u8 = f32::INFINITY as u8;
    assert!(y == u8::MAX);
}

#[kani::proof]
fn check_f32_to_i8_above_max() {
    let y: i8 = 200.0f32 as i8;
    assert!(y == i8::MAX);
}

#[kani::proof]
fn check_f32_to_i8_below_min() {
    let y: i8 = (-200.0f32) as i8;
    assert!(y == i8::MIN);
}

// f64 saturating casts
#[kani::proof]
fn check_f64_to_u8_above_max() {
    let y: u8 = 300.0f64 as u8;
    assert!(y == u8::MAX);
}

#[kani::proof]
fn check_f64_to_i8_below_min() {
    let y: i8 = (-200.0f64) as i8;
    assert!(y == i8::MIN);
}

// In-range casts should truncate toward zero
#[kani::proof]
fn check_f32_truncation() {
    let y: i8 = (-99.9f32) as i8;
    assert!(y == -99);
}

#[kani::proof]
fn check_f64_to_u64_saturation() {
    let x: f64 = u64::MAX as f64; // = 2^64 in f64
    let y: u64 = x as u64;
    kani::assert(y == u64::MAX, "matches");
}

#[kani::proof]
fn check_f64_to_u128_saturation() {
    let x: f64 = u128::MAX as f64; // = 2^128 in f64
    let y: u128 = x as u128;
    kani::assert(y == u128::MAX, "matches");
}

#[kani::proof]
fn check_f16_to_i16_neg_infinity() {
    let y: i16 = f16::NEG_INFINITY as i16;
    assert!(y == i16::MIN);
}

#[kani::proof]
fn check_f16_to_i32_neg_infinity() {
    let y: i32 = f16::NEG_INFINITY as i32;
    assert!(y == i32::MIN);
}

#[kani::proof]
fn check_f16_to_i64_neg_infinity() {
    let y: i64 = f16::NEG_INFINITY as i64;
    assert!(y == i64::MIN);
}

#[kani::proof]
fn check_f16_to_i128_neg_infinity() {
    let y: i128 = f16::NEG_INFINITY as i128;
    assert!(y == i128::MIN);
}

#[kani::proof]
fn check_f16_to_isize_neg_infinity() {
    let y: isize = f16::NEG_INFINITY as isize;
    assert!(y == isize::MIN);
}

#[kani::proof]
fn check_f16_to_i32_infinity() {
    let y: i32 = f16::INFINITY as i32;
    assert!(y == i32::MAX);
}

macro_rules! check_cast_matches_f64 {
    ($float_ty:ty, $int_ty:ty) => {
        let x: $float_ty = kani::any();
        assert!(x as $int_ty == (x as f64) as $int_ty);
    };
}

#[kani::proof]
fn check_f16_to_int_matches_f64() {
    check_cast_matches_f64!(f16, i8);
    check_cast_matches_f64!(f16, i16);
    check_cast_matches_f64!(f16, i32);
    check_cast_matches_f64!(f16, i64);
    check_cast_matches_f64!(f16, i128);
    check_cast_matches_f64!(f16, isize);
    check_cast_matches_f64!(f16, u8);
    check_cast_matches_f64!(f16, u16);
    check_cast_matches_f64!(f16, u32);
    check_cast_matches_f64!(f16, u64);
    check_cast_matches_f64!(f16, u128);
    check_cast_matches_f64!(f16, usize);
}

#[kani::proof]
fn check_f32_to_int_matches_f64() {
    check_cast_matches_f64!(f32, i8);
    check_cast_matches_f64!(f32, i16);
    check_cast_matches_f64!(f32, i32);
    check_cast_matches_f64!(f32, i64);
    check_cast_matches_f64!(f32, i128);
    check_cast_matches_f64!(f32, isize);
    check_cast_matches_f64!(f32, u8);
    check_cast_matches_f64!(f32, u16);
    check_cast_matches_f64!(f32, u32);
    check_cast_matches_f64!(f32, u64);
    check_cast_matches_f64!(f32, u128);
    check_cast_matches_f64!(f32, usize);
}
