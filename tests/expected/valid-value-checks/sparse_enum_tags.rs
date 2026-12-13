// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z valid-value-checks
//! Check the tag of a fieldless enum whose discriminants leave many gaps: every value between two
//! discriminants is invalid, however many gaps there are.

#[repr(u8)]
#[derive(Clone, Copy)]
#[allow(dead_code)]
enum Evens {
    A0 = 0,
    A2 = 2,
    A4 = 4,
    A6 = 6,
    A8 = 8,
    A10 = 10,
    A12 = 12,
    A14 = 14,
    A16 = 16,
    A18 = 18,
    A20 = 20,
    A22 = 22,
    A24 = 24,
    A26 = 26,
    A28 = 28,
    A30 = 30,
    A32 = 32,
    A34 = 34,
    A36 = 36,
}

fn read(byte: u8) -> Evens {
    unsafe { *(&byte as *const u8 as *const Evens) }
}

#[kani::proof]
fn discriminant_valid() {
    let byte: u8 = kani::any_where(|b: &u8| *b % 2 == 0 && *b <= 36);
    let _e = read(byte);
}

#[kani::proof]
fn gap_should_fail() {
    let _e = read(1);
}

#[kani::proof]
fn last_gap_should_fail() {
    let _e = read(35);
}
