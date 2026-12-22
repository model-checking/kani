// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z valid-value-checks

//! Check that Kani reports a read of an enum whose tag is invalid, for the tags that the layout's
//! valid range admits: the values between discriminants that are not contiguous, the tag of an
//! enum with data and an aggregate layout, the discriminants of uninhabited variants, and the
//! values of a niche-encoded enum that encode no variant. Each harness reads one invalid value
//! through a raw pointer, which is UB (Miri: "constructing invalid value"), and each uses its own
//! type, so the failure names the harness.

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

#[derive(Clone, Copy)]
enum Void {}

#[derive(Clone, Copy)]
#[repr(u8)]
enum GapU8 {
    A = 0,
    B = 2,
}

/// The value between two discriminants.
#[kani::proof]
fn gap_between_discriminants() {
    let v: GapU8 = read_as([1]);
    std::hint::black_box(v);
}

#[derive(Clone, Copy)]
#[repr(u8)]
enum GapAtEnd {
    A = 0,
    B = 1,
    C = 2,
    D = 5,
}

/// The last value of a gap that ends at the largest discriminant.
#[kani::proof]
fn gap_at_end() {
    let v: GapAtEnd = read_as([4]);
    std::hint::black_box(v);
}

#[derive(Clone, Copy)]
#[repr(u8)]
enum OutsideRange {
    A = 3,
    B = 5,
}

/// The values outside the discriminants' range stay invalid.
#[kani::proof]
fn below_first_discriminant() {
    let v: OutsideRange = read_as([2]);
    std::hint::black_box(v);
}

#[derive(Clone, Copy)]
#[repr(i8)]
enum NegativeGap {
    A = -2,
    B = 0,
    C = 1,
}

/// `-1` is between the discriminants `-2` and `0`.
#[kani::proof]
fn negative_gap() {
    let v: NegativeGap = read_as((-1i8).to_ne_bytes());
    std::hint::black_box(v);
}

#[derive(Clone, Copy)]
#[repr(u16)]
enum WideGap {
    A = 0,
    B = 0x100,
}

#[kani::proof]
fn wide_tag_gap() {
    let v: WideGap = read_as(1u16.to_ne_bytes());
    std::hint::black_box(v);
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
    let v: I64Gap = read_as(1i64.to_ne_bytes());
    std::hint::black_box(v);
}

/// `Option<[u8; 2]>` has a direct tag and an aggregate layout.
#[kani::proof]
fn option_array_tag() {
    let v: Option<[u8; 2]> = read_as([2, 0, 0]);
    std::hint::black_box(v);
}

#[derive(Clone, Copy)]
#[repr(u8)]
enum DataPair {
    A(u8, u8),
    B(u8, u8),
}

#[kani::proof]
fn repr_u8_data_tag() {
    let v: DataPair = read_as([7, 0, 0]);
    std::hint::black_box(v);
}

#[derive(Clone, Copy)]
#[repr(C)]
enum CTagged {
    A(u32),
    B(u16),
}

/// The tag of a `#[repr(C)]` enum is a `c_int`.
#[kani::proof]
fn repr_c_data_tag() {
    let mut bytes = [0u8; 8];
    bytes[..4].copy_from_slice(&2u32.to_ne_bytes());
    let v: CTagged = read_as(bytes);
    std::hint::black_box(v);
}

#[derive(Clone, Copy)]
#[repr(u8)]
enum Untyped {
    A(u8) = 0,
    B(u16) = 1,
}

/// A byte written through a `*mut u8` over the tag, then a typed read.
#[kani::proof]
fn untyped_write_of_tag() {
    let mut b = Untyped::A(0);
    unsafe { (&raw mut b as *mut u8).write(5) };
    let c = unsafe { *(&raw const b) };
    std::hint::black_box(&c);
}

#[derive(Clone, Copy)]
#[repr(u8)]
enum ScalarPairGap {
    A(u8) = 0,
    B(u8) = 2,
}

/// An enum with data and a scalar pair layout, whose discriminants have a gap.
#[kani::proof]
fn scalar_pair_gap() {
    let v: ScalarPairGap = read_as([1, 0]);
    std::hint::black_box(v);
}

#[derive(Clone, Copy)]
#[repr(u8)]
enum AggregateGap {
    A([u8; 2]) = 1,
    B([u8; 2]) = 3,
}

#[kani::proof]
fn aggregate_gap() {
    let v: AggregateGap = read_as([2, 0, 0]);
    std::hint::black_box(v);
}

#[derive(Clone, Copy)]
#[repr(u8)]
enum UninhabitedVariant {
    A(u8) = 0,
    B(u8, Void) = 1,
    C(u8) = 2,
}

/// The tag 1 selects a variant that has no valid value.
#[kani::proof]
fn uninhabited_variant_tag() {
    let v: UninhabitedVariant = read_as([1, 0]);
    std::hint::black_box(v);
}

#[derive(Clone, Copy)]
#[repr(u8)]
enum AllUninhabited {
    A(u8, Void),
    B(u16, Void),
}

/// No tag is valid when every variant is uninhabited.
#[kani::proof]
fn all_variants_uninhabited() {
    let v: AllUninhabited = read_as([0, 0, 0, 0]);
    std::hint::black_box(v);
}

#[derive(Clone, Copy)]
enum NicheSlots {
    A,
    B(bool),
    C,
}

/// `A` is 2 and `C` is 4. The value 3 is the slot of the untagged variant `B` in the niche range,
/// which encodes no variant.
#[kani::proof]
fn niche_untagged_slot() {
    let v: NicheSlots = read_as([3]);
    std::hint::black_box(v);
}

#[derive(Clone, Copy)]
enum NicheUninhabited {
    A,
    B(bool),
    C(Void),
    D,
}

/// `A` is 2, `C` is 4 and `D` is 5: 4 selects a variant that has no valid value.
#[kani::proof]
fn niche_uninhabited_variant() {
    let v: NicheUninhabited = read_as([4]);
    std::hint::black_box(v);
}

#[derive(Clone, Copy)]
#[repr(u8)]
enum Inner {
    A = 0,
    B = 2,
}

/// `None` is 255, so 1 is `Some` of an invalid `Inner`.
#[kani::proof]
fn option_of_gap() {
    let v: Option<Inner> = read_as([1]);
    std::hint::black_box(v);
}

/// `Option<char>` was reported as unsupported: a surrogate is not a valid `Some`.
#[kani::proof]
fn option_char_surrogate() {
    let v: Option<char> = read_as(0xD800u32.to_ne_bytes());
    std::hint::black_box(v);
}

#[derive(Clone, Copy)]
#[repr(C)]
struct Holder {
    x: u8,
    e: Option<[u8; 2]>,
    y: u8,
}

/// An aggregate enum in a struct field: its tag is at offset 1.
#[kani::proof]
fn struct_field_tag() {
    let v: Holder = read_as([0, 5, 0, 0, 0]);
    std::hint::black_box(v);
}

#[derive(Clone, Copy)]
#[repr(u8)]
enum Element {
    A(u8) = 1,
    B(u8) = 3,
}

/// The third element of an array has the tag 2, between the discriminants.
#[kani::proof]
fn array_element_tag() {
    let v: [Element; 3] = read_as([1, 0, 3, 0, 2, 0]);
    std::hint::black_box(v);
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

/// A struct whose layout is the enum's scalar.
#[kani::proof]
fn transparent_wrapper_gap() {
    let v: Wrapper = read_as([1]);
    std::hint::black_box(v);
}

/// The validity of a niche-encoded enum with an aggregate layout can't be expressed: Kani
/// reports that it can't check it, even for this valid value (`None`).
#[kani::proof]
fn option_option_array_unsupported() {
    let v: Option<Option<[u8; 2]>> = read_as([2, 0, 0]);
    std::hint::black_box(v);
}
