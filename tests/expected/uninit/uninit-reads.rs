// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks
//! Reads of uninitialized memory that `-Z uninit-checks` reports: padding read through a pointer
//! cast, by `transmute` or by `raw_eq`; the bytes `realloc` adds; a union field larger than the one
//! written; values made by `assume_init` without a write, including a struct with an unwritten
//! field that is passed by value and an unused array; and the metadata of a pointer whose bytes
//! are uninitialized. The cases not reported yet are `tests/kani/Uninit/fixme_*`.

#![feature(core_intrinsics, custom_mir)]
#![allow(internal_features)]

use std::alloc::{Layout, alloc, dealloc, realloc};
use std::intrinsics::mir::*;
use std::mem::MaybeUninit;

#[repr(C)]
#[derive(Clone, Copy)]
struct Padded {
    a: u8,
    // one byte of padding at offset 1
    b: u16,
}

#[derive(Clone, Copy)]
union WithPadding {
    unit: (),
    padded: Padded,
}

union Wide {
    small: u8,
    big: u64,
}

struct Two {
    a: u32,
    b: u32,
}

#[inline(never)]
fn first(t: Two) -> u32 {
    t.a
}

#[custom_mir(dialect = "runtime")]
unsafe fn metadata_of_thin(p: *const *const i32) -> () {
    mir! {
        {
            RET = PtrMetadata(*p);
            Return()
        }
    }
}

#[custom_mir(dialect = "runtime")]
unsafe fn metadata_of_slice(p: *const *const [i32]) -> usize {
    mir! {
        {
            RET = PtrMetadata(*p);
            Return()
        }
    }
}

#[kani::proof]
fn read_padding_byte_should_fail() {
    let s = Padded { a: 1, b: 2 };
    let _v = unsafe { (&raw const s).cast::<u8>().add(1).read() };
}

#[kani::proof]
fn read_padding_in_wider_integer_should_fail() {
    let s = Padded { a: 1, b: 2 };
    let _v = unsafe { (&raw const s).cast::<u32>().read() };
}

#[kani::proof]
fn transmute_padding_to_integer_should_fail() {
    let s = Padded { a: 1, b: 2 };
    let _v: u32 = unsafe { std::mem::transmute(s) };
}

#[kani::proof]
fn raw_eq_reads_padding_should_fail() {
    let a: (u8, u16) = (1, 2);
    let b: (u8, u16) = (1, 2);
    let _eq = unsafe { std::intrinsics::raw_eq(&a, &b) };
}

#[kani::proof]
fn read_tail_after_realloc_grow_should_fail() {
    unsafe {
        let small = Layout::from_size_align(4, 1).unwrap();
        let p = alloc(small);
        assert!(!p.is_null());
        p.write_bytes(7, 4);
        let q = realloc(p, small, 8);
        assert!(!q.is_null());
        let _v = q.add(6).read();
        dealloc(q, Layout::from_size_align(8, 1).unwrap());
    }
}

#[kani::proof]
fn write_small_field_read_big_field_should_fail() {
    let w = Wide { small: 1 };
    let _v = unsafe { w.big };
}

#[kani::proof]
fn assume_init_uninit_integer_should_fail() {
    let _v: u32 = unsafe { MaybeUninit::<u32>::uninit().assume_init() };
}

#[kani::proof]
fn assume_init_unwritten_array_element_should_fail() {
    let mut a = [MaybeUninit::<u8>::uninit(); 4];
    a[0].write(5);
    a[2].write(6);
    let _v = unsafe { a[1].assume_init() };
}

#[kani::proof]
fn assume_init_written_array_element_should_pass() {
    let mut a = [MaybeUninit::<u8>::uninit(); 4];
    a[0].write(5);
    a[2].write(6);
    assert_eq!(unsafe { a[2].assume_init() }, 6);
}

/// An array of `bool` made from uninitialized memory is UB even if it is never read.
#[kani::proof]
fn assume_init_uninit_bool_array_unused_should_fail() {
    let a: [bool; 1] = unsafe { MaybeUninit::uninit().assume_init() };
    let _kept = a;
}

/// The whole struct must be initialized when it is passed by value, though only `a` is read.
#[kani::proof]
fn struct_with_uninit_field_passed_by_value_should_fail() {
    let mut m = MaybeUninit::<Two>::uninit();
    unsafe { (&raw mut (*m.as_mut_ptr()).a).write(7) };
    let _v = first(unsafe { m.assume_init() });
}

#[kani::proof]
fn metadata_of_uninit_thin_pointer_should_fail() {
    let p = MaybeUninit::<*const i32>::uninit();
    unsafe { metadata_of_thin(p.as_ptr()) };
}

#[kani::proof]
fn metadata_of_slice_pointer_with_uninit_len_should_fail() {
    let mut p = MaybeUninit::<*const [i32]>::uninit();
    unsafe {
        (*p.as_mut_ptr().cast::<[usize; 2]>())[0] = 4;
        let _len = metadata_of_slice(p.as_ptr());
    }
}

#[kani::proof]
fn metadata_of_slice_pointer_should_pass() {
    let a = [1i32, 2, 3];
    let p: *const [i32] = &a;
    assert_eq!(unsafe { metadata_of_slice(&raw const p) }, 3);
}

/// A copy of a union keeps every byte that is not padding in all of its fields, such as byte 0.
#[kani::proof]
fn union_copy_keeps_field_bytes_should_pass() {
    let mut u = WithPadding { unit: () };
    unsafe { (&raw mut u).cast::<u8>().write_bytes(0xff, 4) };
    let copy = u;
    assert_eq!(unsafe { (&raw const copy).cast::<u8>().read() }, 0xff);
}
