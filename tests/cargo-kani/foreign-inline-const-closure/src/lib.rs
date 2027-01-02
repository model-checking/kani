// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Check that Kani compiles closures that another crate defines inside an inline constant
//! (<https://github.com/model-checking/kani/issues/5101>). Kani used to look up the attributes of
//! the constant that encloses such a closure, which rustc does not store in crate metadata, and
//! panic.

#[kani::proof]
fn inline_const() {
    assert_eq!(other_crate::in_inline_const(), 7);
}

#[kani::proof]
fn nested_inline_const() {
    let x: u8 = kani::any();
    assert_eq!(other_crate::nested_in_inline_const(x), x.wrapping_add(1));
}
