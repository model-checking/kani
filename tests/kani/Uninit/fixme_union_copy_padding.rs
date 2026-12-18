// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks
// kani-verify-fail
//! A union whose bytes are all written through a raw pointer, then copied as a value: a copy keeps
//! only the bytes that are not padding in some field, so the copy's byte 1, padding in every field,
//! is uninitialized and each harness is UB.
//! FIXME: Kani verifies all of them: <https://github.com/model-checking/kani/issues/5301>.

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

#[derive(Clone, Copy)]
union Inner {
    unit: (),
    padded: Padded,
}

#[derive(Clone, Copy)]
union Nested {
    inner: Inner,
}

#[repr(C)]
struct Wrapper {
    u: WithPadding,
    x: u32,
}

const FILLED: WithPadding = unsafe { std::mem::transmute::<u32, WithPadding>(u32::MAX) };

fn filled() -> WithPadding {
    let mut u = WithPadding { unit: () };
    unsafe { (&raw mut u).cast::<u8>().write_bytes(0xff, 4) };
    u
}

#[inline(never)]
fn read_bytes(u: WithPadding) -> [u8; 4] {
    unsafe { *(&raw const u).cast::<[u8; 4]>() }
}

#[kani::proof]
fn copy_by_assignment() {
    let mut u = WithPadding { unit: () };
    unsafe { (&raw mut u).cast::<u8>().write_bytes(0xff, 4) };
    let copy = u;
    let _v = unsafe { *(&raw const copy).cast::<[u8; 4]>() };
}

#[kani::proof]
fn copy_as_argument() {
    let _v = read_bytes(filled());
}

#[kani::proof]
fn copy_by_transmute() {
    let mut u = WithPadding { unit: () };
    unsafe { (&raw mut u).cast::<u8>().write_bytes(0xff, 4) };
    let _v: u32 = unsafe { std::mem::transmute(u) };
}

#[kani::proof]
fn copy_by_ptr_read() {
    let mut u = WithPadding { unit: () };
    unsafe { (&raw mut u).cast::<u8>().write_bytes(0xff, 4) };
    let copy = unsafe { std::ptr::read(&raw const u) };
    let _v = unsafe { *(&raw const copy).cast::<[u8; 4]>() };
}

#[kani::proof]
fn copy_into_struct() {
    let w = Wrapper { u: filled(), x: 0 };
    let _v = unsafe { *(&raw const w).cast::<[u8; 4]>() };
}

#[kani::proof]
fn copy_of_constant() {
    let copy = FILLED;
    let _v = unsafe { *(&raw const copy).cast::<[u8; 4]>() };
}

#[kani::proof]
fn copy_of_nested_union() {
    let mut n = Nested { inner: Inner { unit: () } };
    unsafe { (&raw mut n).cast::<u8>().write_bytes(0xff, 4) };
    let copy = n;
    let _v = unsafe { *(&raw const copy).cast::<[u8; 4]>() };
}
