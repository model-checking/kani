// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z valid-value-checks -Z mem-predicates

//! Check that Kani's validity predicate for enums is exact: for every value of the bytes,
//! `can_dereference` holds if and only if the bytes are a valid value of the enum.

#![allow(dead_code)]

fn can_dereference<T>(ptr: *const T) -> bool {
    kani::mem::can_dereference(ptr)
}

#[derive(Clone, Copy)]
enum Void {}

#[derive(Clone, Copy)]
#[repr(u8)]
enum GapU8 {
    A = 0,
    B = 2,
}

#[derive(Clone, Copy)]
#[repr(i8)]
enum NegativeGap {
    A = -2,
    B = 0,
    C = 1,
}

#[derive(Clone, Copy)]
#[repr(i8)]
enum Wrapping {
    Less = -1,
    Equal = 0,
    Greater = 1,
}

#[derive(Clone, Copy)]
#[repr(u16)]
enum WideGap {
    A = 0,
    B = 0x100,
}

#[derive(Clone, Copy)]
#[repr(i64)]
enum I64Gap {
    A = i64::MIN,
    B = 0,
    C = i64::MAX,
}

#[derive(Clone, Copy)]
#[repr(u8)]
enum DataPair {
    A(u8, u8),
    B(u8, u8),
}

#[derive(Clone, Copy)]
#[repr(u8)]
enum ScalarPairGap {
    A(u8) = 0,
    B(u8) = 2,
}

#[derive(Clone, Copy)]
#[repr(u8)]
enum AggregateGap {
    A([u8; 2]) = 1,
    B([u8; 2]) = 3,
}

#[derive(Clone, Copy)]
#[repr(u8)]
enum UninhabitedVariant {
    A(u8) = 0,
    B(u8, Void) = 1,
    C(u8) = 2,
}

#[derive(Clone, Copy)]
#[repr(u8)]
enum AllUninhabited {
    A(u8, Void),
    B(u16, Void),
}

#[derive(Clone, Copy)]
enum NicheSlots {
    A,
    B(bool),
    C,
}

#[derive(Clone, Copy)]
enum NicheUninhabited {
    A,
    B(bool),
    C(Void),
    D,
}

/// Whether the byte `b` is a valid value of `T`, as `can_dereference` decides.
fn byte_is_valid<T>(b: &u8) -> bool {
    can_dereference(b as *const u8 as *const T)
}

#[kani::proof]
fn fieldless_enums() {
    let b: u8 = kani::any();
    assert_eq!(byte_is_valid::<GapU8>(&b), b == 0 || b == 2);
    assert_eq!(byte_is_valid::<NegativeGap>(&b), matches!(b as i8, -2 | 0 | 1));
    assert_eq!(byte_is_valid::<Wrapping>(&b), matches!(b as i8, -1..=1));
}

#[kani::proof]
fn wide_tags() {
    let w: u16 = kani::any();
    assert_eq!(can_dereference(&w as *const u16 as *const WideGap), w == 0 || w == 0x100);
    let d: i64 = kani::any();
    assert_eq!(
        can_dereference(&d as *const i64 as *const I64Gap),
        d == i64::MIN || d == 0 || d == i64::MAX
    );
}

#[kani::proof]
fn enums_with_data() {
    let bytes: [u8; 3] = kani::any();
    assert_eq!(can_dereference(&bytes as *const [u8; 3] as *const Option<[u8; 2]>), bytes[0] <= 1);
    assert_eq!(can_dereference(&bytes as *const [u8; 3] as *const DataPair), bytes[0] <= 1);
    assert_eq!(
        can_dereference(&bytes as *const [u8; 3] as *const AggregateGap),
        bytes[0] == 1 || bytes[0] == 3
    );
    let pair: [u8; 2] = kani::any();
    assert_eq!(
        can_dereference(&pair as *const [u8; 2] as *const ScalarPairGap),
        pair[0] == 0 || pair[0] == 2
    );
    assert_eq!(
        can_dereference(&pair as *const [u8; 2] as *const UninhabitedVariant),
        pair[0] == 0 || pair[0] == 2
    );
    let word: u32 = kani::any();
    assert!(!can_dereference(&word as *const u32 as *const AllUninhabited));
}

#[kani::proof]
fn niche_enums() {
    let b: u8 = kani::any();
    assert_eq!(byte_is_valid::<NicheSlots>(&b), matches!(b, 0 | 1 | 2 | 4));
    assert_eq!(byte_is_valid::<NicheUninhabited>(&b), matches!(b, 0 | 1 | 2 | 5));
    assert_eq!(byte_is_valid::<Option<GapU8>>(&b), matches!(b, 0 | 2 | 255));
    assert_eq!(byte_is_valid::<Option<Option<bool>>>(&b), matches!(b, 0 | 1 | 2 | 255));
    let c: u32 = kani::any();
    assert_eq!(
        can_dereference(&c as *const u32 as *const Option<char>),
        char::from_u32(c).is_some() || c == u32::MAX
    );
}
