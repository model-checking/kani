// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z valid-value-checks
// kani-verify-fail
//! A `&mut Context` stored while its `Context` is alive, then read from memory after the `Context`
//! is dead and only passed on, never dereferenced. A reference cannot dangle, so the harness is
//! UB. Dropping a suspended future asynchronously reaches the same state through the compiler
//! (<https://github.com/rust-lang/rust/issues/164704>).
//! FIXME: Kani verifies it: <https://github.com/model-checking/kani/issues/3759>.

use std::mem::MaybeUninit;
use std::task::{Context, Waker};

#[inline(never)]
fn pass_on(cx: &mut Context<'_>) {
    std::hint::black_box(cx);
}

#[kani::proof]
fn stale_context_read_from_memory() {
    let mut slot = MaybeUninit::<&'static mut Context<'static>>::uninit();
    {
        let mut cx = Context::from_waker(Waker::noop());
        let r: &mut Context<'_> = &mut cx;
        // Store the reference with an extended lifetime while `cx` is alive.
        slot.write(unsafe {
            std::mem::transmute::<&mut Context<'_>, &'static mut Context<'static>>(r)
        });
    }
    pass_on(unsafe { slot.assume_init_read() });
}
