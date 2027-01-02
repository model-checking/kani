// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Reads through misaligned raw pointers whose value is never used, or whose type is zero-sized.
//! rustc's MIR optimizations delete such reads before Kani's own alignment check sees the MIR, but
//! rustc's check, which runs before the optimizations, keeps their checks when UB checks are on, as
//! the debug assertions of this test turn them on. Miri reports each harness without `ok` in its
//! name as undefined behavior.

#![allow(unused, path_statements, unused_must_use)]

/// A pointer `offset` bytes past the start of an 8-aligned buffer.
fn at<T>(buf: &mut [u64; 4], offset: usize) -> *mut T {
    unsafe { (buf.as_mut_ptr() as *mut u8).add(offset).cast() }
}

struct Pair {
    a: u32,
    b: u32,
}

/// A read whose value only feeds an unused expression.
#[kani::proof]
fn unused_masked_read() {
    let mut buf = [0u64; 4];
    let p = at::<u32>(&mut buf, 1);
    let _ = unsafe { *p } & 1;
}

/// An unused comparison of a read.
#[kani::proof]
fn unused_compared_read() {
    let mut buf = [0u64; 4];
    let p = at::<u32>(&mut buf, 1);
    (unsafe { *p }) == 0;
}

/// A read of a field whose value is unused.
#[kani::proof]
fn unused_field_read() {
    let mut buf = [0u64; 4];
    let p = at::<Pair>(&mut buf, 1);
    let _ = unsafe { (*p).b } | 0;
}

/// A read of a zero-sized value whose alignment is 4.
#[kani::proof]
fn zero_sized_read() {
    let mut buf = [0u64; 4];
    let p = at::<[u32; 0]>(&mut buf, 1);
    let z = unsafe { *p };
    std::hint::black_box(z);
}

/// The same reads through aligned pointers.
#[kani::proof]
fn aligned_ok() {
    let mut buf = [0u64; 4];
    let _ = unsafe { *at::<u32>(&mut buf, 4) } & 1;
    (unsafe { *at::<u32>(&mut buf, 8) }) == 0;
    let _ = unsafe { (*at::<Pair>(&mut buf, 8)).b } | 0;
    std::hint::black_box(unsafe { *at::<[u32; 0]>(&mut buf, 12) });
}
