// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks

//! A call through a local function pointer whose only value reifies one function has the effect
//! of a call to that function: the padding it writes through a cast pointer is caught when the
//! caller reads its value, as after a direct call.

/// Write a value with padding bytes over the `u128` behind `ptr`.
#[inline(never)]
fn write_padded(ptr: *mut u128) {
    unsafe { *(ptr as *mut (u8, u32, u64)) = (4, 4, 4) };
}

#[kani::proof]
fn local_reify_late_read() {
    let mut value: u128 = 0;
    let write: fn(*mut u128) = write_padded;
    write(&raw mut value);
    let _read: u128 = value; // UB: This reads a padding byte.
}

#[kani::proof]
fn direct_call_late_read() {
    let mut value: u128 = 0;
    write_padded(&raw mut value);
    let _read: u128 = value; // UB: This reads a padding byte.
}
