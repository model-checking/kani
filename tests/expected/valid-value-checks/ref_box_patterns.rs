// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z valid-value-checks
//! More ways of producing an invalid reference or `Box`
//! (<https://github.com/model-checking/kani/issues/3759>): a misaligned one made by `transmute`
//! (also inside `ManuallyDrop` or `MaybeDangling`), one whose bytes are overwritten through a raw
//! pointer and then used, a null one, and one whose slice length makes its size exceed
//! `isize::MAX`. The cases these checks do not cover yet are the `fixme_ref_*` and `fixme_box_*`
//! tests of `tests/kani/ValidValues`.

#![feature(maybe_dangling)]

use std::mem::{ManuallyDrop, MaybeDangling, transmute};

fn misaligned() -> *mut u32 {
    let words = Box::leak(Box::new([0u32; 2]));
    words.as_mut_ptr().cast::<u8>().wrapping_add(1).cast::<u32>()
}

#[repr(align(8))]
struct Aligned {
    unit: (),
}

struct Tailed {
    _head: u64,
    _tail: [u8],
}

#[kani::proof]
fn transmute_misaligned_ref_should_fail() {
    let r: ManuallyDrop<&u32> = unsafe { transmute(misaligned()) };
    let _ = r;
}

#[kani::proof]
fn transmute_misaligned_mut_ref_should_fail() {
    let r: ManuallyDrop<&mut u32> = unsafe { transmute(misaligned()) };
    let _ = r;
}

#[kani::proof]
fn transmute_misaligned_box_should_fail() {
    let b: ManuallyDrop<Box<u32>> = unsafe { transmute(misaligned()) };
    let _ = b;
}

/// `MaybeDangling` allows a dangling reference, but not a misaligned one.
#[kani::proof]
fn maybe_dangling_misaligned_ref_should_fail() {
    let halves = [0u16; 2];
    let p = halves.as_ptr().cast::<u8>().wrapping_add(1).cast::<u16>();
    let r: MaybeDangling<&u16> = unsafe { transmute(MaybeDangling::new(p)) };
    let _ = r;
}

#[kani::proof]
fn maybe_dangling_null_ref_should_fail() {
    let null = MaybeDangling::new(std::ptr::null::<u8>());
    let r: MaybeDangling<&u8> = unsafe { transmute(null) };
    let _ = r;
}

#[kani::proof]
fn maybe_dangling_freed_ref_valid() {
    let p = Box::into_raw(Box::new(7u32));
    unsafe { drop(Box::from_raw(p)) };
    let r: MaybeDangling<&u32> = unsafe { transmute(MaybeDangling::new(p.cast_const())) };
    let _ = r;
}

/// The bytes of the `Box` are overwritten with the address 1; taking the address of a field of
/// its pointee uses the `Box`.
#[kani::proof]
fn overwritten_box_field_misaligned_should_fail() {
    let mut b = Box::new(Aligned { unit: () });
    unsafe { (&raw mut b).cast::<usize>().write(1) };
    let _f = &b.unit;
    std::mem::forget(b);
}

/// The place `*b` is mentioned, but not read, while `b` is null.
#[kani::proof]
fn mention_null_box_should_fail() {
    let mut b = Box::new(());
    unsafe { (&raw mut b).cast::<usize>().write(0) };
    let _ = *b;
    std::mem::forget(b);
}

/// A null reference to a zero-sized type, made by reborrowing a reference whose bytes were
/// overwritten with 0.
#[kani::proof]
fn reborrow_null_zst_ref_should_fail() {
    let mut x = &();
    unsafe { (&raw mut x).cast::<usize>().write(0) };
    let r: &() = &*x;
    std::hint::black_box(r);
}

#[kani::proof]
fn zst_ref_at_dangling_address_valid() {
    let p = std::ptr::NonNull::<()>::dangling().as_ptr().cast_const();
    let r: &() = unsafe { &*p };
    std::hint::black_box(r);
}

#[kani::proof]
fn slice_ref_too_big_should_fail() {
    let p = Box::into_raw(Box::new(0u8));
    let _s: &[u8] = unsafe { transmute((p, usize::MAX)) };
}

/// The size of a type with a slice tail includes its head.
#[kani::proof]
fn tailed_ref_too_big_should_fail() {
    let p = Box::into_raw(Box::new(0u64));
    let _t: &Tailed = unsafe { transmute((p, isize::MAX as usize)) };
}

/// A slice of zero-sized elements has size 0 whatever its length.
#[kani::proof]
fn zst_slice_ref_max_len_valid() {
    let p = std::ptr::NonNull::<()>::dangling().as_ptr().cast_const();
    let s: &[()] = unsafe { transmute((p, usize::MAX)) };
    assert_eq!(s.len(), usize::MAX);
}
