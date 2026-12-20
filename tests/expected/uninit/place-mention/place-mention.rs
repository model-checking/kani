// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks

//! `let _ = *p;` reads nothing behind `p`, but computing the place `*p` reads the pointer `p`
//! itself, which must be initialized (https://github.com/model-checking/kani/issues/5302).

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

#[kani::proof]
fn place_mention_through_init_pointer() {
    let x = 5u8;
    let p: *const u8 = &raw const x;
    unsafe {
        let _ = *p;
    }
}

/// `let _ = *p;` reads the initialized pointer `p`, not the uninitialized byte it points to.
#[kani::proof]
fn place_mention_of_uninit_pointee() {
    let x = MaybeUninit::<u8>::uninit();
    let p = x.as_ptr();
    unsafe {
        let _ = *p;
    }
}
