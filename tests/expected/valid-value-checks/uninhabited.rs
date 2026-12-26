// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z valid-value-checks
//! Check that reading a value of an uninhabited type through a raw pointer is reported as an
//! invalid value, since no bytes make a valid value of such a type.
//! A zero-sized uninhabited type, such as `Void` itself, is not covered: rustc replaces its read
//! with a constant before Kani sees the MIR.
//! Note that we use `black_box` hint to ensure the logic doesn't get removed as dead code.

#[derive(Clone, Copy)]
enum Void {}

#[derive(Clone, Copy)]
struct S(u8, Void);

#[derive(Clone, Copy)]
enum One {
    #[allow(dead_code)]
    A(u8, Void),
}

#[derive(Clone, Copy)]
enum WithUninhabitedVariant {
    A(u8),
    #[allow(dead_code)]
    B(u8, Void),
}

#[kani::proof]
fn check_read_struct() {
    let byte: u8 = 0;
    let s: S = unsafe { *(&raw const byte as *const S) };
    std::hint::black_box(&s);
}

#[kani::proof]
fn check_read_tuple() {
    let byte: u8 = 0;
    let t: (u8, Void) = unsafe { *(&raw const byte as *const (u8, Void)) };
    std::hint::black_box(&t);
}

#[kani::proof]
fn check_read_one_variant_enum() {
    let byte: u8 = 0;
    let one: One = unsafe { *(&raw const byte as *const One) };
    std::hint::black_box(&one);
}

/// A pointer to an empty enum is a common way to model an opaque type: casting to it and back is
/// fine as long as no value of the empty enum is read.
#[kani::proof]
fn check_opaque_pointer_ok() {
    let mut byte: u8 = kani::any();
    let opaque = &raw mut byte as *mut Void;
    let back = opaque as *mut u8;
    assert_eq!(unsafe { *back }, byte);
}

/// The same holds for a cast back from the opaque pointer to a pointer to a type with validity
/// requirements.
#[kani::proof]
fn check_opaque_pointer_to_bool_ok() {
    let mut value: bool = kani::any();
    let opaque = &raw mut value as *mut Void;
    let back = opaque as *mut bool;
    assert_eq!(unsafe { *back }, value);
}

/// An uninhabited variant doesn't make the inhabited variants of an enum invalid.
#[kani::proof]
fn check_inhabited_variant_ok() {
    let e = WithUninhabitedVariant::A(kani::any());
    let copy: WithUninhabitedVariant = unsafe { *(&raw const e as *const WithUninhabitedVariant) };
    assert!(matches!(copy, WithUninhabitedVariant::A(_)));
}
