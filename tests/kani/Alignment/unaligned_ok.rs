// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Accesses at misaligned addresses that are not undefined behavior: Kani's alignment check of
//! reads and writes through raw pointers must not report them. Miri accepts each harness.

use std::cell::Cell;
use std::hint::black_box;
use std::ptr::{self, NonNull, addr_of, addr_of_mut};

/// A pointer `offset` bytes past the start of an 8-aligned buffer.
fn at<T>(buf: &mut [u64; 4], offset: usize) -> *mut T {
    unsafe { (buf.as_mut_ptr() as *mut u8).add(offset).cast() }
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

#[repr(C, align(8))]
struct S8 {
    a: u32,
    b: u32,
}

#[derive(Clone, Copy)]
enum Single {
    Only(u32),
}

#[kani::proof]
fn unaligned_read_write_u32() {
    let mut buf = [0u64; 4];
    let p = at::<u32>(&mut buf, 1);
    unsafe { p.write_unaligned(0xdead_beef) };
    assert_eq!(unsafe { p.read_unaligned() }, 0xdead_beef);
}

#[kani::proof]
fn unaligned_read_write_char() {
    let mut buf = [0u64; 4];
    let p = at::<char>(&mut buf, 3);
    unsafe { ptr::write_unaligned(p, 'k') };
    assert_eq!(unsafe { ptr::read_unaligned(p) }, 'k');
}

#[kani::proof]
fn unaligned_read_write_pointer() {
    let mut buf = [0u64; 4];
    let x = 1u8;
    let p = at::<*const u8>(&mut buf, 5);
    unsafe { p.write_unaligned(&x) };
    assert_eq!(unsafe { p.read_unaligned() }, &x as *const u8);
}

#[kani::proof]
fn unaligned_read_write_cell_and_union() {
    let mut buf = [0u64; 4];
    let c = at::<Cell<u32>>(&mut buf, 1);
    unsafe { c.write_unaligned(Cell::new(4)) };
    assert_eq!(unsafe { c.read_unaligned() }.get(), 4);
    let u = at::<U>(&mut buf, 13);
    unsafe { u.write_unaligned(U { f: 6 }) };
    assert_eq!(unsafe { u.read_unaligned().f }, 6);
}

#[kani::proof]
fn packed_field_unaligned() {
    let mut s = Packed { x: 1, y: 2 };
    unsafe { addr_of_mut!(s.y).write_unaligned(3) };
    assert_eq!(unsafe { addr_of!(s.y).read_unaligned() }, 3);
    assert_eq!(s.x, 1);
}

/// A packed struct has alignment 1, so its fields can be read through any pointer to it.
#[kani::proof]
fn packed_struct_behind_pointer() {
    let mut buf = [0u64; 4];
    let p = at::<Packed>(&mut buf, 1);
    unsafe { p.write_unaligned(Packed { x: 1, y: 5 }) };
    let y = unsafe { (*p).y };
    assert_eq!(y, 5);
}

#[kani::proof]
fn aligned_read_write() {
    let mut buf = [0u64; 4];
    let p = at::<u32>(&mut buf, 4);
    unsafe { ptr::write(p, 8) };
    assert_eq!(unsafe { ptr::read(p) }, 8);
    let q = at::<u64>(&mut buf, 8);
    unsafe { *q = 9 };
    assert_eq!(unsafe { *q }, 9);
}

/// Bytes have alignment 1.
#[kani::proof]
fn bytes_at_odd_addresses() {
    let mut buf = [0u64; 4];
    let s = ptr::slice_from_raw_parts_mut(at::<u8>(&mut buf, 3), 5);
    unsafe { (*s)[4] = 7 };
    assert_eq!(unsafe { (*s)[4] }, 7);
}

/// A dangling but aligned pointer is enough for a zero-sized read.
#[kani::proof]
fn zero_sized_read_through_dangling() {
    let p = NonNull::<[u64; 0]>::dangling();
    black_box(unsafe { p.read() });
}

/// The discriminant of an enum with a single variant is not stored, so reading it reads nothing.
#[kani::proof]
fn single_variant_discriminant() {
    let mut buf = [0u64; 4];
    let p = at::<Single>(&mut buf, 1);
    black_box(unsafe { matches!(*p, Single::Only(_)) });
}

/// A raw borrow of a field behind a misaligned pointer accesses nothing.
#[kani::proof]
fn raw_borrow_of_field_then_read_unaligned() {
    let mut buf = [0u64; 4];
    let p = at::<S8>(&mut buf, 1);
    let q = unsafe { addr_of!((*p).b) };
    black_box(unsafe { q.read_unaligned() });
}

/// A reference to a field only has to be aligned for the field's type: `b` is 4-aligned even
/// though the struct is not 8-aligned.
#[kani::proof]
fn borrow_aligned_field_of_misaligned_struct() {
    let mut buf = [0u64; 4];
    let p = at::<S8>(&mut buf, 4);
    let b = unsafe { &(*p).b };
    assert_eq!(*b, 0);
}
