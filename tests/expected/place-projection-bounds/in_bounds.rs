// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Check that projections that respect in-bounds pointer arithmetic are accepted: a projection
//! that does not move the pointer is fine for any pointer, and one may reach the allocation's end.
//! See <https://github.com/model-checking/kani/issues/5376>.

use std::hint::black_box;
use std::mem::MaybeUninit;
use std::ptr::{null, slice_from_raw_parts};

#[repr(C)]
struct S {
    a: u32,
    b: u32,
}

#[repr(C)]
struct Dst<T: ?Sized> {
    h: u32,
    t: T,
}

#[repr(C, packed)]
struct Packed {
    a: u8,
    b: u32,
}

#[repr(C)]
union U {
    a: u32,
    b: u64,
}

#[kani::proof]
fn offset_zero_of_null() {
    let s: *const S = null();
    let array: *const [u8; 8] = null();
    let zsts: *const [(); 8] = null();
    let union: *const U = null();
    unsafe {
        black_box(&raw const (*s).a);
        black_box(&raw const (*array)[0]);
        black_box(&raw const (*zsts)[6]);
        black_box(&raw const (*union).b);
    }
}

#[kani::proof]
fn offset_zero_of_dangling() {
    let p = Box::into_raw(Box::new(S { a: 1, b: 2 }));
    unsafe { drop(Box::from_raw(p)) };
    black_box(unsafe { &raw const (*p).a });
}

#[kani::proof]
fn end_of_the_allocation() {
    let a = 0u32;
    let p = &raw const a as *const S;
    black_box(unsafe { &raw const (*p).b });
}

#[kani::proof]
fn uninitialized_struct() {
    let mut s = MaybeUninit::<S>::uninit();
    let p = s.as_mut_ptr();
    unsafe {
        (&raw mut (*p).a).write(1);
        (&raw mut (*p).b).write(2);
        assert_eq!(s.assume_init().b, 2);
    }
}

#[kani::proof]
fn packed_field() {
    let s = Packed { a: 1, b: 2 };
    let p = &raw const s;
    assert_eq!(unsafe { (&raw const (*p).b).read_unaligned() }, 2);
}

#[kani::proof]
fn slice_index() {
    let a: [u8; 4] = kani::any();
    let p = &raw const a as *const [u8];
    let i: usize = kani::any_where(|i| *i < 4);
    assert_eq!(unsafe { *&raw const (*p)[i] }, a[i]);
}

/// The length in a raw slice pointer does not matter, only the projection does.
#[kani::proof]
fn slice_index_with_excessive_length() {
    let a = [0u32; 4];
    let p = slice_from_raw_parts(&raw const a as *const u32, usize::MAX);
    let i: usize = kani::any_where(|i| *i <= 4);
    black_box(unsafe { &raw const (*p)[i] });
}

#[kani::proof]
fn unsized_field() {
    let s = Dst { h: 1, t: [1u32, 2] };
    let p: *const Dst<[u32]> = &raw const s;
    assert_eq!(unsafe { *&raw const (*p).t[1] }, 2);
}

#[kani::proof]
fn trait_object_field() {
    let s = Dst { h: 1, t: 5u64 };
    let p: *const Dst<dyn Send> = &raw const s;
    black_box(unsafe { &raw const (*p).t });
}
