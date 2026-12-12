// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks

//! A transmute from a value without unions into a type with unions nested in it (e.g. `[T; N]`
//! to `[MaybeUninit<T>; N]` in `array::IntoIter`) gives each union byte the state of the source
//! byte at its offset: initialized for a data byte, uninitialized for a padding byte.

use std::mem::{MaybeUninit, transmute};

#[kani::proof]
fn array_into_iter_ok() {
    let mut iter = IntoIterator::into_iter([0usize, 1]);
    assert_eq!(iter.next(), Some(0));
    assert_eq!(iter.next(), Some(1));
    assert_eq!(iter.next(), None);
}

#[kani::proof]
#[kani::unwind(4)]
fn for_loop_over_array_ok() {
    let mut sum = 0usize;
    for x in [1usize, 2] {
        sum += x;
    }
    assert_eq!(sum, 3);
}

/// The data bytes of `(u8, u16)` are 0, 2 and 3: byte 1 is padding.
#[kani::proof]
fn transmute_data_byte_ok() {
    let bytes: [MaybeUninit<u8>; 4] = unsafe { transmute((1u8, 2u16)) };
    let i: usize = kani::any_where(|i: &usize| *i != 1 && *i < 4);
    let _ = unsafe { bytes[i].assume_init() };
}

#[kani::proof]
fn transmute_padding_byte_ub() {
    let bytes: [MaybeUninit<u8>; 4] = unsafe { transmute((1u8, 2u16)) };
    let _ = unsafe { bytes[1].assume_init() };
}
