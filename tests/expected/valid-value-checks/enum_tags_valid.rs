// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z valid-value-checks

//! The valid twins of `enum_tags_invalid.rs`: reading every valid value of these enums through a
//! raw pointer is not UB, and decodes to the expected variant.

#![allow(dead_code)]

use std::mem::size_of;

/// Bytes aligned for every type below.
#[repr(C, align(8))]
struct Bytes<const N: usize>([u8; N]);

/// Read `bytes` as a `T` through a raw pointer.
fn read_as<T: Copy, const N: usize>(bytes: [u8; N]) -> T {
    assert!(size_of::<T>() == N);
    let bytes = Bytes(bytes);
    unsafe { *(&raw const bytes.0 as *const T) }
}

/// Any of `values`.
fn any_of<T: Copy + PartialEq + kani::Arbitrary, const N: usize>(values: [T; N]) -> T {
    let v: T = kani::any();
    kani::assume(values.contains(&v));
    v
}

#[derive(Clone, Copy)]
enum Void {}

#[derive(Clone, Copy)]
#[repr(u8)]
enum GapU8 {
    A = 0,
    B = 2,
}

#[kani::proof]
fn gap_between_discriminants() {
    let b = any_of([0u8, 2]);
    let v: GapU8 = read_as([b]);
    assert_eq!(matches!(v, GapU8::B), b == 2);
}

#[derive(Clone, Copy)]
#[repr(u8)]
enum GapAtEnd {
    A = 0,
    B = 1,
    C = 2,
    D = 5,
}

#[kani::proof]
fn gap_at_end() {
    let b = any_of([0u8, 1, 2, 5]);
    let v: GapAtEnd = read_as([b]);
    assert_eq!(v as u8, b);
}

#[derive(Clone, Copy)]
#[repr(u8)]
enum OutsideRange {
    A = 3,
    B = 5,
}

#[kani::proof]
fn below_first_discriminant() {
    let b = any_of([3u8, 5]);
    let v: OutsideRange = read_as([b]);
    assert_eq!(v as u8, b);
}

#[derive(Clone, Copy)]
#[repr(i8)]
enum NegativeGap {
    A = -2,
    B = 0,
    C = 1,
}

#[kani::proof]
fn negative_gap() {
    let d = any_of([-2i8, 0, 1]);
    let v: NegativeGap = read_as(d.to_ne_bytes());
    assert_eq!(v as i8, d);
}

/// The valid tags `0xff`, `0` and `1` are one range that wraps around.
#[derive(Clone, Copy)]
#[repr(i8)]
enum Wrapping {
    Less = -1,
    Equal = 0,
    Greater = 1,
}

#[kani::proof]
fn wrapping_tags() {
    let d = any_of([-1i8, 0, 1]);
    let v: Wrapping = read_as(d.to_ne_bytes());
    assert_eq!(v as i8, d);
}

#[derive(Clone, Copy)]
#[repr(u16)]
enum WideGap {
    A = 0,
    B = 0x100,
}

#[kani::proof]
fn wide_tag_gap() {
    let d = any_of([0u16, 0x100]);
    let v: WideGap = read_as(d.to_ne_bytes());
    assert_eq!(v as u16, d);
}

#[derive(Clone, Copy)]
#[repr(i64)]
enum I64Gap {
    A = i64::MIN,
    B = 0,
    C = i64::MAX,
}

#[kani::proof]
fn i64_gap() {
    let d = any_of([i64::MIN, 0, i64::MAX]);
    let v: I64Gap = read_as(d.to_ne_bytes());
    assert_eq!(v as i64, d);
}

#[kani::proof]
fn option_array_tag() {
    let tag = any_of([0u8, 1]);
    let payload: [u8; 2] = kani::any();
    let v: Option<[u8; 2]> = read_as([tag, payload[0], payload[1]]);
    assert_eq!(v.is_some(), tag == 1);
    if let Some(array) = v {
        assert_eq!(array, payload);
    }
}

#[derive(Clone, Copy)]
#[repr(u8)]
enum DataPair {
    A(u8, u8),
    B(u8, u8),
}

#[kani::proof]
fn repr_u8_data_tag() {
    let tag = any_of([0u8, 1]);
    let (x, y): (u8, u8) = kani::any();
    let v: DataPair = read_as([tag, x, y]);
    match v {
        DataPair::A(a, b) => assert!(tag == 0 && a == x && b == y),
        DataPair::B(a, b) => assert!(tag == 1 && a == x && b == y),
    }
}

#[derive(Clone, Copy)]
#[repr(C)]
enum CTagged {
    A(u32),
    B(u16),
}

#[kani::proof]
fn repr_c_data_tag() {
    let tag = any_of([0u32, 1]);
    let payload: u32 = kani::any();
    let mut bytes = [0u8; 8];
    bytes[..4].copy_from_slice(&tag.to_ne_bytes());
    bytes[4..].copy_from_slice(&payload.to_ne_bytes());
    let v: CTagged = read_as(bytes);
    assert_eq!(matches!(v, CTagged::B(_)), tag == 1);
}

/// A valid tag written through a `*mut u8` over the tag, then a typed read.
#[kani::proof]
fn untyped_write_of_tag() {
    let mut p = DataPair::A(3, 4);
    unsafe { (&raw mut p as *mut u8).write(1) };
    let c = unsafe { *(&raw const p) };
    assert!(matches!(c, DataPair::B(3, 4)));
}

#[derive(Clone, Copy)]
#[repr(u8)]
enum ScalarPairGap {
    A(u8) = 0,
    B(u8) = 2,
}

#[kani::proof]
fn scalar_pair_gap() {
    let tag = any_of([0u8, 2]);
    let x: u8 = kani::any();
    let v: ScalarPairGap = read_as([tag, x]);
    match v {
        ScalarPairGap::A(a) => assert!(tag == 0 && a == x),
        ScalarPairGap::B(b) => assert!(tag == 2 && b == x),
    }
}

#[derive(Clone, Copy)]
#[repr(u8)]
enum AggregateGap {
    A([u8; 2]) = 1,
    B([u8; 2]) = 3,
}

#[kani::proof]
fn aggregate_gap() {
    let tag = any_of([1u8, 3]);
    let v: AggregateGap = read_as([tag, 7, 8]);
    match v {
        AggregateGap::A(a) => assert!(tag == 1 && a == [7, 8]),
        AggregateGap::B(b) => assert!(tag == 3 && b == [7, 8]),
    }
}

#[derive(Clone, Copy)]
#[repr(u8)]
enum UninhabitedVariant {
    A(u8) = 0,
    B(u8, Void) = 1,
    C(u8) = 2,
}

#[kani::proof]
fn uninhabited_variant_tag() {
    let tag = any_of([0u8, 2]);
    let v: UninhabitedVariant = read_as([tag, 9]);
    match v {
        UninhabitedVariant::A(a) => assert!(tag == 0 && a == 9),
        UninhabitedVariant::C(c) => assert!(tag == 2 && c == 9),
    }
}

#[derive(Clone, Copy)]
enum NicheSlots {
    A,
    B(bool),
    C,
}

#[kani::proof]
fn niche_untagged_slot() {
    let b = any_of([0u8, 1, 2, 4]);
    let v: NicheSlots = read_as([b]);
    match v {
        NicheSlots::A => assert_eq!(b, 2),
        NicheSlots::B(x) => assert_eq!(x as u8, b),
        NicheSlots::C => assert_eq!(b, 4),
    }
}

#[derive(Clone, Copy)]
enum NicheUninhabited {
    A,
    B(bool),
    C(Void),
    D,
}

#[kani::proof]
fn niche_uninhabited_variant() {
    let b = any_of([0u8, 1, 2, 5]);
    let v: NicheUninhabited = read_as([b]);
    match v {
        NicheUninhabited::A => assert_eq!(b, 2),
        NicheUninhabited::B(x) => assert_eq!(x as u8, b),
        NicheUninhabited::D => assert_eq!(b, 5),
    }
}

#[derive(Clone, Copy)]
#[repr(u8)]
enum Inner {
    A = 0,
    B = 2,
}

#[kani::proof]
fn option_of_gap() {
    let b = any_of([0u8, 2, 255]);
    let v: Option<Inner> = read_as([b]);
    match v {
        None => assert_eq!(b, 255),
        Some(inner) => assert_eq!(inner as u8, b),
    }
}

/// `Option<char>` used to be reported as unsupported.
#[kani::proof]
fn option_char() {
    let c: char = kani::any();
    let some: Option<char> = read_as((c as u32).to_ne_bytes());
    assert_eq!(some, Some(c));
    let none: Option<char> = read_as(u32::MAX.to_ne_bytes());
    assert_eq!(none, None);
}

#[kani::proof]
fn option_option_bool() {
    let b = any_of([0u8, 1, 2, 255]);
    let v: Option<Option<bool>> = read_as([b]);
    match v {
        None => assert_eq!(b, 255),
        Some(None) => assert_eq!(b, 2),
        Some(Some(x)) => assert_eq!(x as u8, b),
    }
}

#[derive(Clone, Copy)]
#[repr(C)]
struct Holder {
    x: u8,
    e: Option<[u8; 2]>,
    y: u8,
}

#[kani::proof]
fn struct_field_tag() {
    let tag = any_of([0u8, 1]);
    let v: Holder = read_as([4, tag, 5, 6, 7]);
    assert_eq!(v.e.is_some(), tag == 1);
    assert_eq!((v.x, v.y), (4, 7));
}

#[derive(Clone, Copy)]
#[repr(u8)]
enum Element {
    A(u8) = 1,
    B(u8) = 3,
}

#[kani::proof]
fn array_element_tag() {
    let tags: [u8; 3] = [any_of([1u8, 3]), any_of([1u8, 3]), any_of([1u8, 3])];
    let v: [Element; 3] = read_as([tags[0], 0, tags[1], 1, tags[2], 2]);
    assert_eq!(matches!(v[2], Element::B(2)), tags[2] == 3);
}

#[derive(Clone, Copy)]
#[repr(u8)]
enum Wrapped {
    A = 0,
    B = 2,
}

#[derive(Clone, Copy)]
#[repr(transparent)]
struct Wrapper(Wrapped);

#[kani::proof]
fn transparent_wrapper_gap() {
    let b = any_of([0u8, 2]);
    let v: Wrapper = read_as([b]);
    assert_eq!(v.0 as u8, b);
}

/// A transparent wrapper has the validity of its field, so a mutable cast between them is
/// checked like any other write.
#[kani::proof]
fn transparent_wrapper_mutable_cast() {
    let mut w = Wrapper(Wrapped::A);
    let p = &raw mut w as *mut Wrapped;
    unsafe { *p = Wrapped::B };
    assert!(matches!(w.0, Wrapped::B));
}
