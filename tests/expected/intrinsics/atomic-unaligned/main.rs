// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Checks that the atomic intrinsics fail when their pointer is not aligned to the size of the
//! value they access, and verify when it is. The pointer is 4 bytes past the start of a value
//! aligned to 8, so it is never 8-aligned.

#![feature(core_intrinsics)]
#![allow(internal_features)]

use std::intrinsics::{
    AtomicOrdering, atomic_cxchg, atomic_load, atomic_store, atomic_xadd, atomic_xchg,
};

#[repr(C, align(8))]
struct Words([u32; 4]);

/// A pointer to a `u64` at offset 4 of `w`, which is 8-aligned.
fn misaligned(w: &mut Words) -> *mut u64 {
    (&raw mut w.0[1]).cast::<u64>()
}

#[kani::proof]
fn atomic_load_aligned() {
    let mut w = Words([1, 0, 0, 0]);
    let p = (&raw mut w.0[0]).cast::<u64>();
    let v = unsafe { atomic_load::<u64, { AtomicOrdering::Relaxed }, false>(p) };
    assert_eq!(v, u64::from_ne_bytes([1, 0, 0, 0, 0, 0, 0, 0]));
}

#[kani::proof]
fn atomic_load_unaligned() {
    let mut w = Words([0; 4]);
    let p = misaligned(&mut w);
    let _ = unsafe { atomic_load::<u64, { AtomicOrdering::SeqCst }, false>(p) };
}

#[kani::proof]
fn atomic_store_unaligned() {
    let mut w = Words([0; 4]);
    let p = misaligned(&mut w);
    unsafe { atomic_store::<u64, { AtomicOrdering::SeqCst }, false>(p, 1) };
}

#[kani::proof]
fn atomic_xchg_unaligned() {
    let mut w = Words([0; 4]);
    let p = misaligned(&mut w);
    let _ = unsafe { atomic_xchg::<u64, { AtomicOrdering::SeqCst }>(p, 1) };
}

#[kani::proof]
fn atomic_xadd_unaligned() {
    let mut w = Words([0; 4]);
    let p = misaligned(&mut w);
    let _ = unsafe { atomic_xadd::<u64, u64, { AtomicOrdering::SeqCst }>(p, 1) };
}

#[kani::proof]
fn atomic_cxchg_unaligned() {
    let mut w = Words([0; 4]);
    let p = misaligned(&mut w);
    let _ = unsafe {
        atomic_cxchg::<u64, { AtomicOrdering::SeqCst }, { AtomicOrdering::SeqCst }>(p, 0, 1)
    };
}
