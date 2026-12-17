// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Closures that take their environment by value and live in an inline constant. rustc stores no
//! attributes in crate metadata for inline constants.

pub struct Token(pub u8);

fn call_once<F: FnOnce() -> u8>(f: F) -> u8 {
    f()
}

/// The closure is the value of the inline constant.
pub fn in_inline_const() -> u8 {
    call_once(
        const {
            let token = Token(7);
            move || {
                let token = token;
                token.0
            }
        },
    )
}

/// The closure is nested in another closure, as in the initializer of a `thread_local!` key.
pub fn nested_in_inline_const(x: u8) -> u8 {
    let f: fn(u8) -> u8 = const { |x| call_once(move || x.wrapping_add(1)) };
    f(x)
}
