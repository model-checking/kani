// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks

//! A function pointer from a non-capturing closure points to a shim that receives the closure and
//! a tuple of the arguments (`ClosureOnceShim`), not one parameter per argument. A call through it
//! stays unsupported even when its target is known, unlike the same call to an ordinary function.

fn add(a: u8, b: u8) -> u8 {
    a.wrapping_add(b)
}

const ADD_CLOSURE: fn(u8, u8) -> u8 = |a, b| a.wrapping_add(b);

const ADD_ITEM: fn(u8, u8) -> u8 = add;

#[kani::proof]
fn closure_const() {
    assert!(ADD_CLOSURE(1, 2) == 3);
}

#[kani::proof]
fn closure_local() {
    let add_closure: fn(u8, u8) -> u8 = |a, b| a.wrapping_add(b);
    assert!(add_closure(1, 2) == 3);
}

#[kani::proof]
fn item_const() {
    assert!(ADD_ITEM(1, 2) == 3);
}
