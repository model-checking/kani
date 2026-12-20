// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z valid-value-checks
// kani-verify-fail
//! An aligned reference or `Box` whose pointee would end past the last address, never
//! dereferenced: each harness is UB. `ManuallyDrop` and `MaybeDangling` allow a dangling
//! reference, but not one whose pointee wraps around the address space.
//! FIXME: Kani verifies all of them: <https://github.com/model-checking/kani/issues/3759>.

#![feature(maybe_dangling)]

use std::mem::{ManuallyDrop, MaybeDangling, transmute};

#[kani::proof]
fn ref_past_end_of_address_space() {
    let p = std::ptr::without_provenance::<u64>(usize::MAX - 7); // 8-aligned
    let r: ManuallyDrop<&u64> = unsafe { transmute(p) }; // UB: 8 bytes do not fit
    let _ = r;
}

#[kani::proof]
fn box_past_end_of_address_space() {
    let p = std::ptr::without_provenance_mut::<[u8; 8]>(usize::MAX - 3);
    let b: ManuallyDrop<Box<[u8; 8]>> = unsafe { transmute(p) }; // UB: 8 bytes do not fit
    let _ = b;
}

#[kani::proof]
fn maybe_dangling_ref_at_last_address() {
    let r: MaybeDangling<&i8> = unsafe { transmute(usize::MAX) }; // UB: 1 byte does not fit
    let _ = r;
}
