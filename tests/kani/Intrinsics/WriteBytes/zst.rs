// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// Checks that writing zero-sized values does not require `dst` to point to an object.
#![feature(core_intrinsics)]
use std::intrinsics::{volatile_set_memory, write_bytes};
use std::marker::PhantomData;
use std::mem::{MaybeUninit, zeroed};
use std::ptr::{NonNull, null_mut};

#[kani::proof]
fn check_zeroed() {
    let _: () = unsafe { zeroed() };
    let _: PhantomData<u8> = unsafe { zeroed() };
    let _ = MaybeUninit::<[u64; 0]>::zeroed();
}

#[kani::proof]
fn check_write_bytes() {
    let count: usize = kani::any();
    let mut unit = ();
    unsafe {
        write_bytes(&mut unit as *mut (), 0, count);
        write_bytes(NonNull::<[u64; 0]>::dangling().as_ptr(), 0, count);
        write_bytes(null_mut::<()>(), 0, count);
    }
}

#[kani::proof]
fn check_volatile_set_memory() {
    unsafe { volatile_set_memory(NonNull::<()>::dangling().as_ptr(), 0, 1) };
}
