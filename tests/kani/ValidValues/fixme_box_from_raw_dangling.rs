// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z valid-value-checks
// kani-verify-fail
//! A `Box` made by `Box::from_raw` from a pointer that does not point into a live allocation, and
//! passed by value: each harness is UB, since a `Box` cannot dangle.
//! FIXME: Kani verifies all of them: <https://github.com/model-checking/kani/issues/3759>.

#[inline(never)]
fn consume<T: ?Sized>(b: Box<T>) {
    std::mem::forget(b);
}

#[kani::proof]
fn box_from_raw_freed() {
    let raw = Box::into_raw(Box::new(7u32));
    unsafe { drop(Box::from_raw(raw)) };
    consume(unsafe { Box::from_raw(raw) }); // UB: use-after-free
}

#[kani::proof]
fn box_from_raw_past_end() {
    let raw = Box::into_raw(Box::new([7u32; 1])).cast::<u32>().wrapping_add(1);
    consume(unsafe { Box::from_raw(raw) }); // UB: out of bounds
}

#[kani::proof]
fn box_from_raw_no_provenance() {
    let raw = std::ptr::without_provenance_mut::<u32>(64);
    consume(unsafe { Box::from_raw(raw) }); // UB: nothing is allocated there
}

#[kani::proof]
fn box_from_raw_slice_too_long() {
    let raw = Box::into_raw(Box::new([7u32; 2])).cast::<u32>();
    let slice = std::ptr::slice_from_raw_parts_mut(raw, 3);
    consume(unsafe { Box::from_raw(slice) }); // UB: out of bounds
}

#[kani::proof]
fn box_from_raw_freed_str() {
    let raw: *mut str = Box::into_raw(String::from("kani").into_boxed_str());
    unsafe { drop(Box::from_raw(raw)) };
    consume(unsafe { Box::from_raw(raw) }); // UB: use-after-free
}
