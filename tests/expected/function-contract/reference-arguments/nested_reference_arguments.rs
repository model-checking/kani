// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! Check that a call replaced by its contract checks the references that its arguments hold:
//! a generic argument instantiated with a reference, and references in fields of structs,
//! tuples and closures, in the variant that an enum holds, and in array elements.

use std::mem::transmute;

/// The address of a local whose lifetime ended.
fn dead<T>(value: T) -> *const T {
    let local = value;
    &raw const local
}

fn dangling_u32() -> &'static u32 {
    unsafe { transmute(dead(7u32)) }
}

#[kani::ensures(|_| true)]
fn consume<T>(_value: T) -> u8 {
    0
}

#[kani::proof_for_contract(consume)]
fn check_consume() {
    consume(&kani::any::<u32>());
}

#[kani::proof]
#[kani::stub_verified(consume)]
fn generic_argument() {
    consume(dangling_u32());
}

struct Pair<'a> {
    tag: u8,
    value: &'a u32,
}

#[kani::ensures(|_| true)]
fn pair_value(pair: Pair) -> u32 {
    *pair.value + pair.tag as u32
}

#[kani::proof_for_contract(pair_value)]
fn check_pair_value() {
    pair_value(Pair { tag: kani::any_where(|t| *t < 10), value: &kani::any_where(|v| *v < 10) });
}

#[kani::proof]
#[kani::stub_verified(pair_value)]
fn struct_field() {
    pair_value(Pair { tag: 1, value: dangling_u32() });
}

#[kani::ensures(|_| true)]
fn second(pair: (u8, &u32)) -> u32 {
    *pair.1
}

#[kani::proof_for_contract(second)]
fn check_second() {
    second((kani::any(), &kani::any()));
}

#[kani::proof]
#[kani::stub_verified(second)]
fn tuple_field() {
    second((1, dangling_u32()));
}

#[kani::ensures(|_| true)]
fn or_zero(value: Option<&u32>) -> u32 {
    value.copied().unwrap_or(0)
}

#[kani::proof_for_contract(or_zero)]
fn check_or_zero() {
    let value: u32 = kani::any();
    or_zero(if kani::any() { Some(&value) } else { None });
}

#[kani::proof]
#[kani::stub_verified(or_zero)]
fn enum_variant() {
    or_zero(Some(dangling_u32()));
}

/// An enum whose discriminants include a negative one.
#[repr(i8)]
enum Signed<'a> {
    Negative(&'a u32) = -1,
    Zero = 0,
    Positive(&'a u32) = 1,
}

#[kani::ensures(|_| true)]
fn magnitude(value: Signed) -> u32 {
    match value {
        Signed::Negative(r) | Signed::Positive(r) => *r,
        Signed::Zero => 0,
    }
}

#[kani::proof_for_contract(magnitude)]
fn check_magnitude() {
    let value: u32 = kani::any();
    magnitude(match kani::any::<i8>() {
        ..0 => Signed::Negative(&value),
        0 => Signed::Zero,
        1.. => Signed::Positive(&value),
    });
}

#[kani::proof]
#[kani::stub_verified(magnitude)]
fn enum_negative_discriminant() {
    magnitude(Signed::Zero);
    magnitude(Signed::Negative(dangling_u32()));
}

#[kani::ensures(|_| true)]
fn last(values: [&u32; 3]) -> u32 {
    *values[2]
}

#[kani::proof_for_contract(last)]
fn check_last() {
    let value: u32 = kani::any();
    last([&value, &value, &value]);
}

#[kani::proof]
#[kani::stub_verified(last)]
fn array_element() {
    let value = 1u32;
    last([&value, &value, dangling_u32()]);
}

#[kani::ensures(|_| true)]
fn call<F: Fn() -> u32>(f: F) -> u32 {
    f()
}

#[kani::proof_for_contract(call)]
fn check_call() {
    let value: u32 = kani::any();
    let reference = &value;
    call(move || *reference);
}

#[kani::proof]
#[kani::stub_verified(call)]
fn closure_capture() {
    let reference = dangling_u32();
    call(move || *reference);
}
