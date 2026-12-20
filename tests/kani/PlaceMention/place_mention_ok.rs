// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! `let _ = place;` with places that Miri accepts: valid references and `Box`es, a place that goes
//! through no pointer, a dangling reference to a zero-sized type, and raw pointers, whose
//! dereference requires nothing as long as the place is not read.

#[kani::proof]
fn valid_reference() {
    let v = String::from("a");
    let x: &String = &v;
    let _ = *x;
}

#[kani::proof]
fn uninit_local_without_dereference() {
    let x: &'static String;
    #[allow(unused)]
    let _ = x;
}

#[kani::proof]
fn live_box() {
    let x = Box::new(1);
    _ = *x;
    drop(x);
}

#[kani::proof]
fn valid_slice_reference() {
    let v = [1u8, 2, 3];
    let s: &[u8] = &v;
    let _ = *s;
}

#[kani::proof]
fn dangling_zero_sized_reference() {
    let r: &() = unsafe { std::ptr::NonNull::<()>::dangling().as_ref() };
    let _ = *r;
}

#[kani::proof]
fn valid_raw_pointer() {
    let v = 5u32;
    let p = &raw const v;
    unsafe {
        let _ = *p;
    }
}

#[kani::proof]
fn dangling_raw_pointer() {
    let p = Box::into_raw(Box::new(1u32));
    unsafe { drop(Box::from_raw(p)) };
    unsafe {
        let _ = *p;
    }
}

#[kani::proof]
fn misaligned_raw_pointer() {
    let a = [0u32; 2];
    let p = (&raw const a).cast::<u8>().wrapping_add(1).cast::<u32>();
    unsafe {
        let _ = *p;
    }
}

#[kani::proof]
fn null_raw_pointer() {
    let p: *const u32 = std::ptr::null();
    unsafe {
        let _ = *p;
    }
}

struct S {
    _a: u8,
    b: u32,
}

#[kani::proof]
fn field_through_dangling_raw_pointer() {
    let p = Box::into_raw(Box::new(S { _a: 3, b: 4 }));
    unsafe { drop(Box::from_raw(p)) };
    unsafe {
        let _ = (*p).b;
    }
}
