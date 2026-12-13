// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z valid-value-checks
// kani-verify-fail
//! A reference whose bytes are overwritten through a raw pointer, then used as a place without
//! being read as a whole value: each harness is UB, since `r` is misaligned or null.
//! FIXME: Kani verifies all of them: <https://github.com/model-checking/kani/issues/5297>.

#[repr(align(8))]
struct Aligned {
    unit: (),
}

#[kani::proof]
fn overwritten_ref_cast_misaligned() {
    let mut r = &Aligned { unit: () };
    unsafe { (&raw mut r).cast::<usize>().write(1) };
    let _p = r as *const Aligned; // UB: unaligned reference
}

#[kani::proof]
fn overwritten_ref_field_misaligned() {
    let mut r = &Aligned { unit: () };
    unsafe { (&raw mut r).cast::<usize>().write(1) };
    let _f = &r.unit; // UB: unaligned reference
}

#[kani::proof]
fn mention_null_ref() {
    let v = 5i32;
    let mut x: &i32 = &v;
    unsafe { (&raw mut x).cast::<usize>().write(0) };
    let _ = *x; // UB: dereferencing a null reference
}
