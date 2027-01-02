// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Accesses through misaligned raw pointers in the crate under verification. rustc checks most of
//! these when UB checks are on, as the debug assertions of this test turn them on. Kani's own
//! check, which runs in every crate, also covers elements of slices and drops. Miri reports each
//! harness as undefined behavior.

use std::hint::black_box;
use std::ptr::{self, addr_of};

/// A pointer one byte past the start of an 8-aligned buffer: misaligned for any type whose
/// alignment is more than 1.
fn misaligned<T>(buf: &mut [u64; 8]) -> *mut T {
    unsafe { (buf.as_mut_ptr() as *mut u8).add(1).cast() }
}

#[repr(C)]
struct S {
    a: u8,
    b: u32,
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
fn read_u32() {
    let mut buf = [0u64; 8];
    let p = misaligned::<u32>(&mut buf);
    black_box(unsafe { *p });
}

#[kani::proof]
fn read_char() {
    let mut buf = [0u64; 8];
    let p = misaligned::<char>(&mut buf);
    black_box(unsafe { *p });
}

#[kani::proof]
fn write_u64() {
    let mut buf = [0u64; 8];
    let p = misaligned::<u64>(&mut buf);
    unsafe { *p = 5 };
}

#[kani::proof]
fn read_field() {
    let mut buf = [0u64; 8];
    let p = misaligned::<S>(&mut buf);
    black_box(unsafe { (*p).b });
}

#[kani::proof]
fn write_field() {
    let mut buf = [0u64; 8];
    let p = misaligned::<S>(&mut buf);
    unsafe { (*p).b = 3 };
}

#[kani::proof]
fn write_tuple_field() {
    let mut buf = [0u64; 8];
    let p = misaligned::<(u8, u16)>(&mut buf);
    unsafe { (*p).1 = 7 };
}

/// rustc's check skips the elements of slices.
#[kani::proof]
fn read_slice_element() {
    let mut buf = [0u64; 8];
    let s = ptr::slice_from_raw_parts(misaligned::<u32>(&mut buf) as *const u32, 4);
    black_box(unsafe { (*s)[1] });
}

#[kani::proof]
fn write_slice_element() {
    let mut buf = [0u64; 8];
    let s = ptr::slice_from_raw_parts_mut(misaligned::<u16>(&mut buf), 4);
    unsafe { (*s)[2] = 9 };
}

#[kani::proof]
fn read_packed_field() {
    let s = Aligned(Packed { x: 1, y: 2 });
    black_box(unsafe { *addr_of!(s.0.y) });
}

/// A reference to a field must be aligned for the field's type.
#[kani::proof]
fn borrow_field() {
    let mut buf = [0u64; 8];
    let p = misaligned::<S>(&mut buf);
    black_box(unsafe { &(*p).b });
}

/// The assignment drops the value it replaces in place, at a misaligned address.
#[kani::proof]
fn assign_drops_old_value() {
    let mut buf = [0u64; 8];
    let p = misaligned::<String>(&mut buf);
    unsafe { p.write_unaligned(String::new()) };
    unsafe { *p = String::new() };
}
