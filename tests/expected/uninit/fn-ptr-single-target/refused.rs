// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks

//! Calls through a function pointer whose single value the calling body does not prove stay
//! unsupported, whether or not the harness creates delayed UB analysis targets: a pointer read
//! from a field, chosen on a branch, overwritten through a reference, or returned by a call, and
//! a pointer to a `#[track_caller]` function, which reifies to a shim.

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

struct Holder {
    function: fn(u8) -> u8,
}

// The copy intrinsic initializes the destination and creates an analysis target.
#[inline(never)]
fn seed() {
    let source = 7u8;
    let mut destination = 0u8;
    unsafe { std::ptr::copy_nonoverlapping(&source, &mut destination, 1) };
    assert!(destination == source);
}

#[kani::proof]
fn from_field() {
    seed();
    let holder = Holder { function: identity };
    assert!((holder.function)(1) == 1);
}

#[kani::proof]
fn from_branch() {
    let function: fn(u8) -> u8 = if kani::any() { identity } else { double };
    assert!(function(1) >= 1);
}

#[kani::proof]
fn overwritten_through_reference() {
    seed();
    let mut function: fn(u8) -> u8 = identity;
    let reference = &mut function;
    *reference = double;
    assert!(function(1) == 2);
}

#[kani::proof]
fn from_opaque_call() {
    seed();
    let function = std::hint::black_box(identity as fn(u8) -> u8);
    assert!(function(1) == 1);
}

#[kani::proof]
fn track_caller_target() {
    seed();
    let function: fn(u8) -> u8 = tracked;
    assert!(function(1) == 1);
}
