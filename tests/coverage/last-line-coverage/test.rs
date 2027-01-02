// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Checks that `kani-cov` includes the last line of functions with coverage
//! results in both `summary` and `report` (including single-line functions and
//! uncovered regions on the final line).

#[rustfmt::skip]
fn sign(x: i8) -> i8 {
    if x < 0 { -1 }
    else if x > 0 { 1 } else { 0 } }

#[rustfmt::skip]
fn double(x: u8) -> u16 { x as u16 * 2 }

#[kani::proof]
fn check_sign() {
    assert!(sign(5) == 1);
}

#[kani::proof]
fn check_double() {
    let x: u8 = kani::any();
    assert!(double(x) <= 510);
}
