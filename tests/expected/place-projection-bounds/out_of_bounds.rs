// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Check that a projection through a raw pointer that leaves the pointer's allocation is reported,
//! even when a raw borrow means that nothing is read.
//! See <https://github.com/model-checking/kani/issues/5376>.

use std::hint::black_box;
use std::ptr::{addr_of, null, null_mut, slice_from_raw_parts};

#[repr(C)]
struct S {
    a: u32,
    b: u32,
}

#[repr(C)]
struct Outer {
    x: u64,
    s: S,
}

#[repr(C)]
struct ZstTail {
    a: u32,
    z: (),
}

#[repr(C)]
struct Dst<T: ?Sized> {
    h: u32,
    t: T,
}

#[kani::proof]
fn field_of_null() {
    let p: *const S = null();
    black_box(unsafe { &raw const (*p).b });
}

#[kani::proof]
fn mut_field_of_null() {
    let p: *mut S = null_mut();
    black_box(unsafe { &raw mut (*p).b });
}

#[kani::proof]
fn addr_of_field_of_null() {
    let p: *const S = null();
    black_box(unsafe { addr_of!((*p).b) });
}

#[kani::proof]
fn zst_field_of_null() {
    let p: *const ZstTail = null();
    black_box(unsafe { &raw const (*p).z });
}

#[kani::proof]
fn field_of_dangling() {
    let p = Box::into_raw(Box::new(S { a: 1, b: 2 }));
    unsafe { drop(Box::from_raw(p)) };
    black_box(unsafe { &raw const (*p).b });
}

#[kani::proof]
fn field_of_one_past_the_end() {
    let s = S { a: 1, b: 2 };
    let p = (&raw const s).wrapping_add(1);
    black_box(unsafe { &raw const (*p).b });
}

#[kani::proof]
fn nested_field_past_the_allocation() {
    let x = 0u64;
    let p = &raw const x as *const Outer;
    black_box(unsafe { &raw const (*p).s.b });
}

#[kani::proof]
fn index_past_the_allocation() {
    let a = [0u8; 4];
    let p = &raw const a as *const [u8; 8];
    black_box(unsafe { &raw const (*p)[6] });
}

#[kani::proof]
fn slice_index_past_the_allocation() {
    let a = [0u8; 4];
    let p = slice_from_raw_parts(&raw const a as *const u8, 8);
    let i: usize = kani::any_where(|i| *i < 8);
    black_box(unsafe { &raw const (*p)[i] });
}

/// The offset in bytes of the element is a multiple of 2^64, so it wraps around to 0.
#[kani::proof]
fn slice_index_with_wrapping_offset() {
    let a = [0u32; 4];
    let p = slice_from_raw_parts(&raw const a as *const u32, usize::MAX);
    let i: usize = kani::any_where(|i| *i == 1 << 62);
    black_box(unsafe { &raw const (*p)[i] });
}

/// Like `slice_index_with_wrapping_offset`, for an index that counts from the end.
#[kani::proof]
fn slice_pattern_with_wrapping_offset() {
    let a = [0u32; 4];
    let p = slice_from_raw_parts(&raw const a as *const u32, (1 << 62) + 1);
    unsafe {
        if let [.., ref last] = *p {
            black_box(last);
        }
    }
}

#[kani::proof]
fn unsized_field_of_null() {
    let p = slice_from_raw_parts(null::<u32>(), 2) as *const Dst<[u32]>;
    black_box(unsafe { &raw const (*p).t });
}
