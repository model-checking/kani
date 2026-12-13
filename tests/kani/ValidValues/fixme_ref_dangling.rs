// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z valid-value-checks
// kani-verify-fail
//! A reference that does not point into a live allocation, made by `transmute` or read from
//! memory, and never used for an access: each harness is UB, since a reference cannot dangle.
//! FIXME: Kani verifies all of them: <https://github.com/model-checking/kani/issues/3759>.

#[inline(never)]
fn dead_local() -> *const i32 {
    let x = 0i32;
    &raw const x
}

#[kani::proof]
fn transmute_int_to_ref() {
    let _r: &i32 = unsafe { std::mem::transmute(64usize) }; // UB: nothing is allocated there
}

#[kani::proof]
fn transmute_one_past_end_to_ref() {
    let v = 14i32;
    let p = (&raw const v).wrapping_add(1);
    let _r: &i32 = unsafe { std::mem::transmute(p) }; // UB: out of bounds
}

#[kani::proof]
fn transmute_dead_local_to_ref() {
    let _r: &i32 = unsafe { std::mem::transmute(dead_local()) }; // UB: use-after-free
}

/// Not null, so `Some` of a reference one byte before an array.
#[kani::proof]
fn option_ref_before_start() {
    let a = [1u32, 2, 3, 4];
    let p = a.as_ptr().cast::<u8>().wrapping_sub(1);
    let o: Option<&u8> = unsafe { std::mem::transmute(p) }; // UB: out of bounds
    std::hint::black_box(o.is_some());
}

/// `*outer` is a `&mut i32` read from memory that holds an address where nothing is allocated.
#[kani::proof]
fn place_through_dangling_ref_in_memory() {
    let mut inner = std::ptr::without_provenance::<i32>(24);
    let outer = (&raw mut inner).cast::<&'static mut i32>();
    let _p = unsafe { &raw mut **outer }; // UB: dangling reference
}
