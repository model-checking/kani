// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z unstable-options --prove-safety-only

//! `--prove-safety-only` builds the crate without debug assertions, which turns off UB checks and
//! with them rustc's alignment check. Kani's own check stays. Miri reports both harnesses as
//! undefined behavior.

use std::hint::black_box;

/// A pointer one byte past the start of an 8-aligned buffer: misaligned for any type whose
/// alignment is more than 1.
fn misaligned<T>(buf: &mut [u64; 4]) -> *mut T {
    unsafe { (buf.as_mut_ptr() as *mut u8).add(1).cast() }
}

#[kani::proof]
fn safety_only_read() {
    let mut buf = [0u64; 4];
    let p = misaligned::<u32>(&mut buf);
    black_box(unsafe { *p });
}

#[kani::proof]
fn safety_only_write() {
    let mut buf = [0u64; 4];
    let p = misaligned::<u64>(&mut buf);
    unsafe { *p = 5 };
}
