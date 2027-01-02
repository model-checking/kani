// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfloat-lib
#![feature(f16)]
#![feature(f128)]

//! Regression tests for `kani::float::float_to_int_in_range` with non-finite floats
//! (`+∞`, `-∞`, and `NaN`) across float/integer pairs whose lower or upper truncation bound
//! saturates to `±∞` (issues #5411).

extern crate kani;

use kani::float::float_to_int_in_range as in_range;

#[kani::proof]
fn check_f32_u128_non_finite() {
    assert!(!in_range::<f32, u128>(f32::INFINITY));
    assert!(!in_range::<f32, u128>(f32::NEG_INFINITY));
    assert!(!in_range::<f32, u128>(f32::NAN));
    // Finite values still behave as expected.
    assert!(in_range::<f32, u128>(f32::MAX));
    assert!(in_range::<f32, u128>(0.0));
    assert!(in_range::<f32, u128>(-0.0));
    assert!(!in_range::<f32, u128>(-1.0));
}

#[kani::proof]
fn check_f16_wide_int_non_finite() {
    assert!(!in_range::<f16, i32>(f16::NAN));
    assert!(!in_range::<f16, i32>(f16::INFINITY));
    assert!(!in_range::<f16, i32>(f16::NEG_INFINITY));
    assert!(in_range::<f16, i32>(f16::MAX));
    assert!(in_range::<f16, i32>(f16::MIN));
    assert!(!in_range::<f16, i16>(f16::MAX));

    assert!(!in_range::<f16, u16>(f16::INFINITY));
    assert!(!in_range::<f16, u16>(f16::NEG_INFINITY));
    assert!(!in_range::<f16, u16>(f16::NAN));
    assert!(in_range::<f16, u16>(f16::MAX));

    assert!(!in_range::<f16, u128>(f16::INFINITY));
    assert!(!in_range::<f16, i128>(f16::NAN));
    assert!(!in_range::<f16, isize>(f16::NEG_INFINITY));
    assert!(!in_range::<f16, usize>(f16::INFINITY));
}

#[kani::proof]
fn check_symbolic_non_finite_all_float_types() {
    let x: f16 = kani::any();
    kani::assume(!x.is_finite());
    assert!(!in_range::<f16, i32>(x));
    assert!(!in_range::<f16, u16>(x));
    assert!(!in_range::<f16, i16>(x));

    let y: f32 = kani::any();
    kani::assume(!y.is_finite());
    assert!(!in_range::<f32, u128>(y));
    assert!(!in_range::<f32, i32>(y));

    let z: f64 = kani::any();
    kani::assume(!z.is_finite());
    assert!(!in_range::<f64, i128>(z));
    assert!(!in_range::<f64, u128>(z));

    let w: f128 = kani::any();
    kani::assume(!w.is_finite());
    assert!(!in_range::<f128, i128>(w));
    assert!(!in_range::<f128, u128>(w));
}

/// Symbolic soundness check: any value accepted by `float_to_int_in_range` for pairs with
/// infinite bounds must be finite and agree with the saturating `as` cast when converted via
/// `to_int_unchecked`.
#[kani::proof]
fn check_symbolic_infinite_bound_pairs() {
    let f: f16 = kani::any();
    kani::assume(in_range::<f16, i32>(f));
    assert!(f.is_finite());
    let i: i32 = unsafe { f.to_int_unchecked() };
    assert_eq!(i, f as i32);

    let g: f32 = kani::any();
    kani::assume(in_range::<f32, u128>(g));
    assert!(g.is_finite());
    let u: u128 = unsafe { g.to_int_unchecked() };
    assert_eq!(u, g as u128);
}
