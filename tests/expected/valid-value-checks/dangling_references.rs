// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z valid-value-checks

//! A reference must not be dangling, even if it is never dereferenced
//! (<https://doc.rust-lang.org/reference/behavior-considered-undefined.html>). Kani checks the
//! references that are passed to or returned from a function, created from a raw pointer,
//! transmuted, or read from memory. Miri reports undefined behavior on each harness.

use std::hint::black_box;

/// Extend the lifetime of a reference.
#[inline(never)]
fn extend<'a, 'b, T: ?Sized>(x: &'a T) -> &'b T {
    unsafe { &*(x as *const T) }
}

#[inline(never)]
fn extend_mut<'a, 'b, T: ?Sized>(x: &'a mut T) -> &'b mut T {
    unsafe { &mut *(x as *mut T) }
}

/// A reference to a freed `Box` is passed to a function.
#[kani::proof]
fn freed_box_ref_passed() {
    let r: &'static u32 = {
        let b = Box::new(42u32);
        extend(&*b)
    };
    black_box(r);
}

#[inline(never)]
fn dangling_local() -> &'static mut [u8; 64] {
    let mut buffer = black_box([0u8; 64]);
    extend_mut(&mut buffer)
}

/// A function returns a reference to its own local.
#[kani::proof]
fn local_ref_returned() {
    let r = dangling_local();
    black_box(r as *mut [u8; 64]);
}

/// A reference is created from a raw pointer to freed memory.
#[kani::proof]
fn ref_from_freed_raw_pointer() {
    let p: *const u64 = {
        let b = Box::new(7u64);
        &*b as *const u64
    };
    let r: &u64 = unsafe { &*p };
    black_box(r as *const u64);
}

/// A reference is transmuted from an address that is not allocated.
#[kani::proof]
fn ref_transmuted_from_int() {
    let r: &u32 = unsafe { std::mem::transmute::<usize, &u32>(usize::MAX - 3) };
    black_box(r as *const u32);
}

/// A slice reference that goes past the end of its allocation.
#[kani::proof]
fn slice_past_allocation() {
    let a = [1u8, 2, 3];
    let s: &[u8] = unsafe { std::slice::from_raw_parts(a.as_ptr(), 4) };
    black_box(s.as_ptr());
}
