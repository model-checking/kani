// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks
// kani-verify-fail
//! `let _ = *p;` does not read `*p`, but evaluating the place `*p` reads `p`, whose bytes are
//! uninitialized here, so the harness is UB.
//! FIXME: Kani verifies it: <https://github.com/model-checking/kani/issues/5302>.

use std::mem::MaybeUninit;

#[kani::proof]
fn place_mention_through_uninit_pointer() {
    let x = 5u8;
    let mut p: *const u8 = &raw const x;
    let src = MaybeUninit::<*const u8>::uninit();
    unsafe { std::ptr::copy_nonoverlapping(src.as_ptr(), &raw mut p, 1) };
    unsafe {
        let _ = *p;
    }
}
