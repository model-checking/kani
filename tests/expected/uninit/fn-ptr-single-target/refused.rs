// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks

fn identity(value: u8) -> u8 {
    value
}

fn double(value: u8) -> u8 {
    value.wrapping_mul(2)
}

#[track_caller]
fn tracked(value: u8) -> u8 {
    value
}

#[inline(never)]
fn seed() {
    let mut destination = 0u8;
    unsafe { std::ptr::copy_nonoverlapping(&7, &mut destination, 1) };
    assert_eq!(destination, 7);
}

struct Holder {
    function: fn(u8) -> u8,
}

#[kani::proof]
fn from_field() {
    seed();
    let holder = Holder { function: identity };
    let _ = (holder.function)(1);
}

#[kani::proof]
fn from_branch() {
    let function: fn(u8) -> u8 = if kani::any() { identity } else { double };
    let _ = function(1);
}

#[kani::proof]
fn overwritten_through_reference() {
    seed();
    let mut function: fn(u8) -> u8 = identity;
    let reference = &mut function;
    *reference = double;
    let _ = function(1);
}

#[kani::proof]
fn from_opaque_call() {
    seed();
    let function = std::hint::black_box(identity as fn(u8) -> u8);
    let _ = function(1);
}

#[kani::proof]
fn track_caller_target() {
    seed();
    let function: fn(u8) -> u8 = tracked;
    let _ = function(1);
}

fn double_u32(value: u32) -> u32 {
    value.wrapping_mul(2)
}

fn add(a: u8, b: u8) -> u8 {
    a.wrapping_add(b)
}

const ADD_CLOSURE: fn(u8, u8) -> u8 = |a, b| a.wrapping_add(b);

const ADD_ITEM: fn(u8, u8) -> u8 = add;

#[kani::proof]
fn closure_const() {
    let _ = ADD_CLOSURE(1, 2);
}

#[kani::proof]
fn closure_local() {
    let add_closure: fn(u8, u8) -> u8 = |a, b| a.wrapping_add(b);
    let _ = add_closure(1, 2);
}

#[kani::proof]
fn item_calls_without_delayed_targets() {
    assert!(ADD_ITEM(1, 2) == 3);
    let local: fn(u8, u8) -> u8 = add;
    let call: fn(u32) -> u32 = double_u32;
    let value = kani::any();
    assert_eq!((local(1, 2), call(value)), (3, value.wrapping_mul(2)));
}

#[kani::proof]
fn constructor_target() {
    seed();
    let wrap: fn(u8) -> Option<u8> = Some;
    assert!(wrap(1) == Some(1));
}
