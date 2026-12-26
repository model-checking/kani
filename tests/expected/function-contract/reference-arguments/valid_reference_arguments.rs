// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! Check that the checks of the reference arguments of a call replaced by its contract hold for
//! valid references: a reference to live memory, which does not have to be initialized, and a
//! non-null aligned reference to a zero-sized pointee, which does not have to point to live
//! memory.

use std::mem::{MaybeUninit, transmute};
use std::ptr::NonNull;

/// The address of a local whose lifetime ended.
fn dead<T>(value: T) -> *const T {
    let local = value;
    &raw const local
}

#[kani::ensures(|_| true)]
fn first(s: &[u8; 4]) -> u8 {
    s[0]
}

#[kani::proof_for_contract(first)]
fn check_first() {
    first(&kani::any());
}

#[kani::proof]
#[kani::stub_verified(first)]
fn live_local() {
    let local = [1u8, 2, 3, 4];
    first(&local);
}

#[kani::proof]
#[kani::stub_verified(first)]
fn live_heap() {
    let boxed = Box::new([1u8, 2, 3, 4]);
    first(&boxed);
}

#[kani::modifies(x)]
#[kani::ensures(|_| *x == 7)]
fn set(x: &mut u32) {
    *x = 7;
}

#[kani::proof_for_contract(set)]
fn check_set() {
    set(&mut kani::any());
}

#[kani::proof]
#[kani::stub_verified(set)]
fn uninitialized_pointee() {
    let mut memory = MaybeUninit::<u32>::uninit();
    let x: &mut u32 = unsafe { &mut *memory.as_mut_ptr() };
    set(x);
    assert_eq!(unsafe { memory.assume_init() }, 7);
}

#[kani::ensures(|len: &usize| *len == 0)]
fn empty_len(x: &[u8; 0]) -> usize {
    x.len()
}

#[kani::proof_for_contract(empty_len)]
fn check_empty_len() {
    empty_len(&[]);
}

#[kani::proof]
#[kani::stub_verified(empty_len)]
fn zero_sized_from_dangling() {
    let x: &[u8; 0] = unsafe { NonNull::<[u8; 0]>::dangling().as_ref() };
    empty_len(x);
}

#[kani::proof]
#[kani::stub_verified(empty_len)]
fn zero_sized_from_dead_local() {
    let x: &[u8; 0] = unsafe { transmute(dead([0u8; 0])) };
    empty_len(x);
}

#[kani::requires(s.len() < 8)]
#[kani::ensures(|len: &usize| *len < 8)]
fn len(s: &[u8]) -> usize {
    s.len()
}

#[kani::proof_for_contract(len)]
fn check_len() {
    let array: [u8; 4] = kani::any();
    len(&array[..kani::any_where(|n| *n <= 4)]);
}

#[kani::proof]
#[kani::stub_verified(len)]
fn slices() {
    let array = [1u8, 2, 3, 4];
    len(&array[1..]);
    len(&[]);
    let empty_dead: &[u8] =
        unsafe { transmute(std::ptr::slice_from_raw_parts(dead(array).cast::<u8>(), 0)) };
    len(empty_dead);
}

#[kani::ensures(|_| true)]
fn str_len(s: &str) -> usize {
    s.len()
}

#[kani::proof_for_contract(str_len)]
fn check_str_len() {
    str_len("kani");
}

#[kani::proof]
#[kani::stub_verified(str_len)]
fn string_literal() {
    str_len("verified");
}

trait Shape {
    fn area(&self) -> u32;
}

struct Square(u32);

impl Shape for Square {
    fn area(&self) -> u32 {
        self.0
    }
}

#[kani::ensures(|_| true)]
fn area_of(shape: &dyn Shape) -> u32 {
    shape.area()
}

#[kani::proof_for_contract(area_of)]
fn check_area_of() {
    area_of(&Square(kani::any()));
}

#[kani::proof]
#[kani::stub_verified(area_of)]
fn trait_object() {
    let square = Square(3);
    area_of(&square);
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
fn enum_variants() {
    let value = 1u32;
    or_zero(Some(&value));
    or_zero(None);
}
