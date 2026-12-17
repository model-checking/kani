// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z valid-value-checks
// kani-verify-fail
//! A `Box` made by `Box::from_raw` from a misaligned pointer: each harness is UB.
//! FIXME: Kani verifies all of them: <https://github.com/model-checking/kani/issues/5298>.

use std::any::Any;

#[inline(never)]
fn consume<T: ?Sized>(b: Box<T>) {
    std::mem::forget(b);
}

fn misaligned() -> *mut u32 {
    let words = Box::leak(Box::new([0u64; 2]));
    words.as_mut_ptr().cast::<u8>().wrapping_add(1).cast::<u32>()
}

#[kani::proof]
fn box_from_raw_misaligned() {
    consume(unsafe { Box::from_raw(misaligned()) }); // UB: unaligned box
}

#[kani::proof]
fn box_from_raw_misaligned_dyn() {
    let p: *mut dyn Any = misaligned();
    consume(unsafe { Box::from_raw(p) }); // UB: unaligned box
}

#[kani::proof]
fn box_from_raw_misaligned_slice() {
    let p = std::ptr::slice_from_raw_parts_mut(misaligned(), 1);
    consume(unsafe { Box::from_raw(p) }); // UB: unaligned box
}
