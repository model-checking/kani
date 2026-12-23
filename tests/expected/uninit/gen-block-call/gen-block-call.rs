// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z valid-value-checks -Z uninit-checks
// compile-flags: --edition 2024

//! The points-to analysis of the uninit checks used to crash on the call that the `next` of a `gen`
//! block makes to the coroutine, which passes one argument, not a closure and a tuple. The
//! coroutine is now connected like a regular call, and the uninit checks report that they do not
//! support its layout.

#![feature(gen_blocks)]

fn first() -> Option<u8> {
    let mut g = gen {
        let v = 1u8;
        v.yield;
    };
    g.next()
}

#[kani::proof]
fn gen_block_next() {
    assert_eq!(first(), Some(1));
}
