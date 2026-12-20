// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! `let _ = place;` reads and writes nothing, but computing the place loads each pointer it goes
//! through, and a dereference of a reference or of a `Box` requires that pointer to be aligned,
//! non-null and dereferenceable for its pointee. Miri reports undefined behavior for each of these
//! harnesses. The first three are accepted by the borrow checker
//! (https://github.com/rust-lang/rust/issues/164705).

#[kani::proof]
fn uninit_reference() {
    let x: &'static String;
    #[allow(unused)]
    let _ = *x;
}

enum Thing {
    Wut,
}

#[kani::proof]
fn uninit_reference_single_variant_pattern() {
    let x: &Thing;
    #[allow(unused)]
    let Thing::Wut = *x else { panic!() };
}

#[kani::proof]
fn freed_box() {
    let x = Box::new(1);
    drop(x);
    _ = *x;
}

#[kani::proof]
fn null_reference() {
    let v = 5i32;
    let mut x: &i32 = &v;
    unsafe { (&raw mut x).cast::<usize>().write(0) };
    let _ = *x;
}

#[kani::proof]
fn misaligned_reference() {
    let a = [0u32; 2];
    let mut r: &u32 = &a[0];
    let bad = (&raw const a).cast::<u8>().wrapping_add(1);
    unsafe { (&raw mut r).cast::<*const u8>().write(bad) };
    let _ = *r;
}

#[kani::proof]
fn dangling_reference() {
    let v = 5i32;
    let mut r: &i32 = &v;
    let freed = Box::into_raw(Box::new(7i32));
    unsafe { drop(Box::from_raw(freed)) };
    unsafe { (&raw mut r).cast::<*const i32>().write(freed) };
    let _ = *r;
}

#[kani::proof]
fn dangling_slice_reference() {
    let v = [1u8, 2, 3];
    let mut s: &[u8] = &v;
    let freed = Box::into_raw(Box::new([7u8; 3]));
    unsafe { drop(Box::from_raw(freed)) };
    unsafe { (&raw mut s).cast::<*const u8>().write(freed.cast::<u8>()) };
    let _ = *s;
}

struct S {
    _a: u8,
    b: u32,
}

#[kani::proof]
fn field_through_dangling_reference() {
    let v = S { _a: 1, b: 2 };
    let mut r: &S = &v;
    let freed = Box::into_raw(Box::new(S { _a: 3, b: 4 }));
    unsafe { drop(Box::from_raw(freed)) };
    unsafe { (&raw mut r).cast::<*const S>().write(freed) };
    let _ = r.b;
}

/// A slice reference whose length is overwritten with `1 << 63`: its size in bytes, twice the
/// length, would wrap around to 0.
#[kani::proof]
fn overflowing_slice_length() {
    let a = [0u16; 2];
    let mut r: &[u16] = &a;
    unsafe { (&raw mut r).cast::<usize>().add(1).write(1usize << (usize::BITS - 1)) };
    let _ = *r;
}
