// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z valid-value-checks
// kani-verify-fail
//! A reference whose bytes are overwritten through a raw pointer, so that it points to a smaller
//! allocation or to no allocation, then used as a place: each harness is UB, since `*r` must be
//! dereferenceable for its whole type even when nothing, or one byte, is accessed.
//! FIXME: Kani verifies all of them: <https://github.com/model-checking/kani/issues/5297> and
//! <https://github.com/model-checking/kani/issues/3759>.

struct Big {
    first: u8,
    _rest: [u8; 31],
}

#[repr(C)]
struct Pair {
    unit: (),
    byte: u8,
}

#[kani::proof]
fn write_field_through_ref_to_smaller_referent() {
    let mut small = 0u8;
    let mut big = Big { first: 0, _rest: [0; 31] };
    let mut r: &mut Big = &mut big;
    unsafe { (&raw mut r).cast::<*mut u8>().write(&raw mut small) };
    r.first = 1; // UB: `*r` must be dereferenceable for 32 bytes
}

#[kani::proof]
fn read_field_through_ref_to_smaller_referent() {
    let small = 7u8;
    let big = Big { first: 0, _rest: [0; 31] };
    let mut r: &Big = &big;
    unsafe { (&raw mut r).cast::<*const u8>().write(&raw const small) };
    let v = r.first; // UB: `*r` must be dereferenceable for 32 bytes
    std::hint::black_box(v);
}

#[kani::proof]
fn cast_dangling_ref() {
    let mut r = &Pair { unit: (), byte: 0 };
    unsafe { (&raw mut r).cast::<usize>().write(64) };
    let _p = r as *const Pair; // UB: dangling reference
}

#[kani::proof]
fn zst_field_of_dangling_ref() {
    let mut r = &Pair { unit: (), byte: 0 };
    unsafe { (&raw mut r).cast::<usize>().write(64) };
    let _u = r.unit; // UB: dangling reference, although no byte is read
}
