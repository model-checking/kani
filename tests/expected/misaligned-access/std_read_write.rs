// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Reads and writes through misaligned raw pointers in the standard library. Core implements
//! `ptr::read` and `ptr::write` as a plain read and write of the place, and is built without debug
//! assertions, so rustc's alignment check never covered them. Miri reports each harness as
//! undefined behavior: "accessing memory based on pointer with alignment 1, but alignment N is
//! required".

use std::cell::Cell;
use std::ptr::{self, NonNull, addr_of_mut};

/// A pointer one byte past the start of an 8-aligned buffer: misaligned for any type whose
/// alignment is more than 1.
fn misaligned<T>(buf: &mut [u64; 4]) -> *mut T {
    unsafe { (buf.as_mut_ptr() as *mut u8).add(1).cast() }
}

#[repr(C)]
#[derive(Clone, Copy)]
union U {
    f: u32,
    g: [u16; 2],
}

#[repr(C, packed)]
struct Packed {
    x: u8,
    y: u16,
}

/// Puts a `Packed` at an 8-aligned address, so that its field `y` is at an odd one.
#[repr(C, align(8))]
struct Aligned(Packed);

#[kani::proof]
fn ptr_read_u32() {
    let mut buf = [0u64; 4];
    let _v = unsafe { ptr::read(misaligned::<u32>(&mut buf)) };
}

#[kani::proof]
fn ptr_read_char() {
    let mut buf = [0u64; 4];
    let _v = unsafe { ptr::read(misaligned::<char>(&mut buf)) };
}

#[kani::proof]
fn ptr_read_pointer() {
    let mut buf = [0u64; 4];
    let _v = unsafe { ptr::read(misaligned::<*const u8>(&mut buf)) };
}

#[kani::proof]
fn ptr_read_cell() {
    let mut buf = [0u64; 4];
    let _v = unsafe { ptr::read(misaligned::<Cell<u16>>(&mut buf)) };
}

#[kani::proof]
fn ptr_read_union() {
    let mut buf = [0u64; 4];
    let _v = unsafe { ptr::read(misaligned::<U>(&mut buf)) };
}

/// The alignment of a zero-sized type still applies.
#[kani::proof]
fn ptr_read_zero_sized() {
    let mut buf = [0u64; 4];
    let _v = unsafe { ptr::read(misaligned::<[u32; 0]>(&mut buf)) };
}

#[kani::proof]
fn nonnull_read() {
    let mut buf = [0u64; 4];
    let p = NonNull::new(misaligned::<i64>(&mut buf)).unwrap();
    let _v = unsafe { p.read() };
}

#[kani::proof]
fn method_read() {
    let mut buf = [0u64; 4];
    let _v = unsafe { misaligned::<u16>(&mut buf).read() };
}

#[kani::proof]
fn ptr_write_u32() {
    let mut buf = [0u64; 4];
    unsafe { ptr::write(misaligned::<u32>(&mut buf), 7) };
}

#[kani::proof]
fn ptr_write_u64() {
    let mut buf = [0u64; 4];
    unsafe { ptr::write(misaligned::<u64>(&mut buf), 7) };
}

#[kani::proof]
fn ptr_write_char() {
    let mut buf = [0u64; 4];
    unsafe { ptr::write(misaligned::<char>(&mut buf), 'a') };
}

#[kani::proof]
fn ptr_write_pointer() {
    let mut buf = [0u64; 4];
    unsafe { ptr::write(misaligned::<*const u8>(&mut buf), ptr::null()) };
}

#[kani::proof]
fn ptr_write_reference() {
    let mut buf = [0u64; 4];
    let x = 7u32;
    unsafe { ptr::write(misaligned::<&u32>(&mut buf), &x) };
}

#[kani::proof]
fn ptr_write_cell() {
    let mut buf = [0u64; 4];
    unsafe { ptr::write(misaligned::<Cell<u32>>(&mut buf), Cell::new(3)) };
}

#[kani::proof]
fn ptr_write_union() {
    let mut buf = [0u64; 4];
    unsafe { ptr::write(misaligned::<U>(&mut buf), U { f: 3 }) };
}

#[kani::proof]
fn method_write() {
    let mut buf = [0u64; 4];
    unsafe { misaligned::<i32>(&mut buf).write(5) };
}

/// A packed field is misaligned: it must be written with `write_unaligned`.
#[kani::proof]
fn packed_field_write() {
    let mut s = Aligned(Packed { x: 1, y: 2 });
    unsafe { addr_of_mut!(s.0.y).write(3) };
}
