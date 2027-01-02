// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! Check that a call replaced by its contract checks that each of its reference arguments is
//! non-null, aligned and dereferenceable, for the size of the pointee given by its type or by
//! its metadata. Each harness passes an invalid reference, built without a dereference, to a
//! function whose contract holds and that the harness replaces by its contract.

use std::mem::transmute;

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
fn dangling_array() {
    let s: &[u8; 4] = unsafe { transmute(dead([1u8, 2, 3, 4])) };
    first(s);
}

#[kani::ensures(|_| true)]
fn read_mut(x: &mut u32) -> u32 {
    *x
}

#[kani::proof_for_contract(read_mut)]
fn check_read_mut() {
    read_mut(&mut kani::any());
}

#[kani::proof]
#[kani::stub_verified(read_mut)]
fn dangling_mut() {
    let x: &mut u32 = unsafe { transmute(dead(1u32)) };
    read_mut(x);
}

struct Counter {
    count: u32,
}

impl Counter {
    #[kani::ensures(|_| true)]
    fn get(&self) -> u32 {
        self.count
    }
}

#[kani::proof_for_contract(Counter::get)]
fn check_get() {
    Counter { count: kani::any() }.get();
}

#[kani::proof]
#[kani::stub_verified(Counter::get)]
fn dangling_self() {
    let counter: &Counter = unsafe { transmute(dead(Counter { count: 1 })) };
    counter.get();
}

#[kani::requires(!s.is_empty())]
#[kani::ensures(|_| true)]
fn head(s: &[u8]) -> u8 {
    s[0]
}

#[kani::proof_for_contract(head)]
fn check_head() {
    let array: [u8; 4] = kani::any();
    head(&array);
}

#[kani::proof]
#[kani::stub_verified(head)]
fn slice_beyond_allocation() {
    let array = [1u8, 2, 3, 4];
    let s: &[u8] = unsafe { transmute(std::ptr::slice_from_raw_parts(array.as_ptr(), 8)) };
    head(s);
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
fn dangling_trait_object() {
    let shape: &dyn Shape = unsafe { transmute(dead(Square(2)) as *const dyn Shape) };
    area_of(shape);
}

#[repr(align(4))]
struct Aligned([u8; 8]);

#[kani::ensures(|_| true)]
fn load(x: &u32) -> u32 {
    *x
}

#[kani::proof_for_contract(load)]
fn check_load() {
    load(&kani::any());
}

#[kani::proof]
#[kani::stub_verified(load)]
fn misaligned() {
    let bytes = Aligned([0; 8]);
    let x: &u32 = unsafe { transmute(bytes.0.as_ptr().wrapping_add(1)) };
    load(x);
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
fn null_zero_sized() {
    let x: &[u8; 0] = unsafe { transmute(std::ptr::null::<[u8; 0]>()) };
    empty_len(x);
}
