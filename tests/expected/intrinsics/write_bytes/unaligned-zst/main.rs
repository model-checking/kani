// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Checks that `write_bytes` fails when `dst` is not aligned, even if `T` is zero-sized.

#![feature(core_intrinsics)]
#![allow(internal_features)]

use std::intrinsics::write_bytes;

#[kani::proof]
fn main() {
    let mut array = [0u64; 2];
    unsafe {
        let unaligned_ptr = (array.as_mut_ptr() as *mut u8).add(1) as *mut [u64; 0];
        write_bytes(unaligned_ptr, 0, 1);
    }
}
