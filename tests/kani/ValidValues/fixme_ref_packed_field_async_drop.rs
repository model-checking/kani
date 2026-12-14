// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// compile-flags: --edition 2021
// kani-flags: -Z valid-value-checks
// kani-verify-fail
//! The async drop of a packed struct passes a `Pin<&mut A>` to the field's async destructor, which
//! is misaligned (<https://github.com/rust-lang/rust/issues/164721>). The destructor does not use
//! it, but the reference is invalid, so the harness is UB.
//! FIXME: Kani verifies it: <https://github.com/model-checking/kani/issues/5307>.

#![feature(async_drop)]
#![allow(incomplete_features)]

use std::future::{AsyncDrop, Future};
use std::pin::{Pin, pin};
use std::task::{Context, Waker};

struct A(u32);

impl Drop for A {
    fn drop(&mut self) {}
}

impl AsyncDrop for A {
    async fn drop(self: Pin<&mut Self>) {}
}

#[repr(C, packed)]
struct Packed(u8, A);

/// Aligned to 8, so that `A` at offset 1 of `Packed` is misaligned wherever it is placed.
#[repr(C, align(8))]
struct Holder {
    p: Packed,
}

async fn owns_packed() {
    let _h = Holder { p: Packed(0, A(7)) };
}

#[kani::proof]
fn async_drop_of_packed_field() {
    let _ = pin!(owns_packed()).poll(&mut Context::from_waker(Waker::noop()));
}
