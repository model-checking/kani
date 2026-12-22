// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks

//! A call initializes the data bytes of each parameter, as an assignment does for its place, so a
//! parameter that may alias a delayed UB target is marked on entry to the body. Its padding stays
//! uninitialized (https://github.com/model-checking/kani/issues/5263).

use std::mem::MaybeUninit;

fn fill<F: FnMut(usize) -> u8>(mut f: F, out: &mut [MaybeUninit<u8>]) {
    for i in 0..out.len() {
        unsafe { out.get_unchecked_mut(i).write(f(i)) };
    }
}

/// The closure environment, a reference, is the parameter `f` of `fill`.
#[kani::proof]
#[kani::unwind(3)]
fn fill_captured_ref() {
    let input: [u8; 2] = kani::any();
    let mut out = [MaybeUninit::<u8>::uninit(); 2];
    fill(|i| input[i], &mut out);
    assert_eq!(unsafe { out[0].assume_init() }, input[0]);
}

#[kani::proof]
#[kani::unwind(3)]
fn fill_no_capture() {
    let mut out = [MaybeUninit::<u8>::uninit(); 2];
    fill(|i| i as u8, &mut out);
    assert_eq!(unsafe { out[1].assume_init() }, 1);
}

#[inline(never)]
fn first(a: &u64) -> u64 {
    *a
}

#[inline(never)]
fn first_of_param(pair: (u64, u64)) -> u64 {
    first(&pair.0)
}

#[inline(never)]
fn first_of_local(pair: (u64, u64)) -> u64 {
    let copy = (pair.0, pair.1);
    first(&copy.0)
}

/// The analysis is context-insensitive, so `a` in `first` may point to `value`, a target, and to
/// the parameter `pair`.
#[kani::proof]
fn param_read() {
    let mut value: u64 = 0;
    let p = &raw mut value as *mut (u8, u32) as *mut u64;
    unsafe { *p = 1 };
    let x = first(&value);
    let y = first_of_param((2, 3));
    assert!(x + y == 3);
}

#[kani::proof]
fn local_read() {
    let mut value: u64 = 0;
    let p = &raw mut value as *mut (u8, u32) as *mut u64;
    unsafe { *p = 1 };
    let x = first(&value);
    let y = first_of_local((2, 3));
    assert!(x + y == 3);
}

/// UB: the read of `value` includes the padding of `(u8, u32)`.
#[kani::proof]
fn target_padding_read() {
    let mut value: u64 = 0;
    let p = &raw mut value as *mut (u8, u32);
    unsafe { *p = (1, 2) };
    let _ = first(&value);
}

/// Reads `pair` through a pointer that a transmute of a reference gives, which makes `pair` a
/// target. A raw borrow would mark `pair` by its layout in the local checks.
#[inline(never)]
fn read_param<T: Copy>(pair: (u8, u32)) -> T {
    let start = unsafe { std::mem::transmute::<&(u8, u32), *const [u8; 8]>(&pair) };
    unsafe { *(start as *const T) }
}

/// Byte 0 of `(u8, u32)` is a data byte in either field order.
#[kani::proof]
fn param_data_read() {
    let _ = read_param::<u8>((7, 9));
}

/// UB: three bytes of `(u8, u32)` are padding.
#[kani::proof]
fn param_padding_read() {
    let _ = read_param::<[u8; 8]>((7, 9));
}
