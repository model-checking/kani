// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Discriminant reads through misaligned raw pointers. A discriminant read reads the tag of the
//! enum without copying the place, so rustc's alignment check never covered it, in any crate.
//! Miri reports each harness as undefined behavior: "accessing memory based on pointer with
//! alignment 1, but alignment N is required".

use std::hint::black_box;
use std::num::NonZeroU32;

/// A pointer one byte past the start of an 8-aligned buffer: misaligned for any type whose
/// alignment is more than 1.
fn misaligned<T>(buf: &mut [u64; 4]) -> *const T {
    unsafe { (buf.as_mut_ptr() as *mut u8).add(1).cast() }
}

#[derive(Clone, Copy)]
enum Tagged {
    A(u32),
    B(u64),
}

#[kani::proof]
fn option_matches() {
    let mut buf = [0u64; 4];
    let p = misaligned::<Option<u32>>(&mut buf);
    black_box(unsafe { matches!(*p, Some(_)) });
}

#[kani::proof]
fn tagged_matches() {
    let mut buf = [0u64; 4];
    let p = misaligned::<Tagged>(&mut buf);
    black_box(unsafe { matches!(*p, Tagged::A(_)) });
}

/// A `match` on the place `*p` whose patterns bind nothing reads only the discriminant.
#[kani::proof]
fn tagged_match_arms() {
    let mut buf = [0u64; 4];
    let p = misaligned::<Tagged>(&mut buf);
    let n = unsafe {
        match *p {
            Tagged::A(_) => 1,
            Tagged::B(_) => 2,
        }
    };
    black_box(n);
}

/// A niche-encoded enum, whose tag is the niche of its `NonZeroU32`.
#[kani::proof]
fn niche_matches() {
    let mut buf = [0u64; 4];
    let p = misaligned::<Option<NonZeroU32>>(&mut buf);
    black_box(unsafe { matches!(*p, None) });
}
