// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! A crate built without debug assertions: its reads and writes through misaligned raw pointers
//! must still be reported. Miri reports both harnesses as undefined behavior.

/// A pointer one byte past the start of an 8-aligned buffer: misaligned for any type whose
/// alignment is more than 1.
fn misaligned<T>(buf: &mut [u64; 4]) -> *mut T {
    unsafe { (buf.as_mut_ptr() as *mut u8).add(1).cast() }
}

#[kani::proof]
fn no_debug_assertions_read() {
    let mut buf = [0u64; 4];
    let p = misaligned::<u32>(&mut buf);
    std::hint::black_box(unsafe { *p });
}

#[kani::proof]
fn no_debug_assertions_write() {
    let mut buf = [0u64; 4];
    let p = misaligned::<u64>(&mut buf);
    unsafe { *p = 5 };
}
