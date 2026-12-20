// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z valid-value-checks
//! A misaligned or dangling reference that is only passed on, never dereferenced, made in user
//! code: by reborrowing a raw pointer to a packed field, by `ptr::drop_in_place` on such a field,
//! by `transmute` of its address, or by reborrowing a raw pointer to a dead local. The same
//! references made by the compiler's drop glue or async drop, or read from memory, are the
//! `fixme_ref_packed_field_*` and `fixme_ref_dangling_passed_on` tests of `tests/kani/ValidValues`.

use std::mem::ManuallyDrop;
use std::pin::Pin;
use std::task::{Context, Waker};

struct A(u32);

#[repr(C, packed)]
struct PackedBox {
    tag: u8,
    b: Box<u32>,
}

#[repr(C, packed)]
struct PackedA {
    tag: u8,
    a: A,
}

/// Aligned to 8, so that a field at offset 1 of a packed struct is misaligned wherever it is.
#[repr(C, align(8))]
struct Holder<T> {
    p: T,
}

#[inline(never)]
fn pass_box(r: &mut Box<u32>) {
    std::hint::black_box(r);
}

#[inline(never)]
fn pass_pinned(p: Pin<&mut A>) {
    std::hint::black_box(p);
}

#[inline(never)]
fn pass_context(cx: &mut Context<'_>) {
    std::hint::black_box(cx);
}

#[kani::proof]
fn unaligned_mut_box_passed_on_should_fail() {
    let mut h = Holder { p: PackedBox { tag: 0, b: Box::new(7) } };
    pass_box(unsafe { &mut *(&raw mut h.p.b) });
}

/// The drop glue of `Box<u32>` makes a `&mut Box<u32>` from the pointer.
#[kani::proof]
fn drop_in_place_of_unaligned_box_field_should_fail() {
    let mut h = ManuallyDrop::new(Holder { p: PackedBox { tag: 0, b: Box::new(7) } });
    unsafe { std::ptr::drop_in_place(&raw mut h.p.b) };
}

#[kani::proof]
fn unaligned_pin_mut_passed_on_should_fail() {
    let mut h = Holder { p: PackedA { tag: 0, a: A(7) } };
    pass_pinned(unsafe { Pin::new_unchecked(&mut *(&raw mut h.p.a)) });
}

#[kani::proof]
fn unaligned_pin_mut_by_transmute_should_fail() {
    let mut h = Holder { p: PackedA { tag: 0, a: A(7) } };
    let pinned: Pin<&mut A> = unsafe { std::mem::transmute(&raw mut h.p.a) };
    pass_pinned(pinned);
}

#[kani::proof]
fn dangling_mut_context_passed_on_should_fail() {
    let p: *mut Context<'static>;
    {
        let mut cx = Context::from_waker(Waker::noop());
        p = &raw mut cx;
    }
    pass_context(unsafe { &mut *p });
}

#[kani::proof]
fn live_mut_context_passed_on_valid() {
    let mut cx = Context::from_waker(Waker::noop());
    let p = &raw mut cx;
    pass_context(unsafe { &mut *p });
}

#[kani::proof]
fn aligned_mut_box_passed_on_valid() {
    let mut h = Holder { p: (0u8, Box::new(7u32)) };
    pass_box(&mut h.p.1);
}
