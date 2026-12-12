// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks

//! A call through a constant function pointer, including an associated constant of a generic
//! parameter, has the effect of a call to the function that the constant points to.

/// Write a value with padding bytes over the `u128` behind `ptr`.
#[inline(never)]
fn write_padded(ptr: *mut u128) {
    unsafe { *(ptr as *mut (u8, u32, u64)) = (4, 4, 4) };
}

const WRITE: fn(*mut u128) = write_padded;

trait Writer {
    const WRITE: fn(*mut u128);
}

struct Padded;

impl Writer for Padded {
    const WRITE: fn(*mut u128) = write_padded;
}

/// Calls the writer's function pointer, which is a constant once `W` is known.
#[inline(never)]
fn write_with<W: Writer>(ptr: *mut u128) {
    (W::WRITE)(ptr)
}

#[kani::proof]
fn const_late_read() {
    let mut value: u128 = 0;
    WRITE(&raw mut value);
    let _read: u128 = value; // UB: This reads a padding byte.
}

#[kani::proof]
fn assoc_const_late_read() {
    let mut value: u128 = 0;
    write_with::<Padded>(&raw mut value);
    let _read: u128 = value; // UB: This reads a padding byte.
}
