// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// compile-flags: --edition 2021
// kani-flags: -Z uninit-checks

//! Two calls through the same function pointer are analyzed independently, as two direct calls
//! to its target are.

#[inline(never)]
fn write_tuple(value: *mut (u8, u32, u64)) {
    unsafe {
        *value = (1, 2, 3);
    }
}

#[kani::proof]
fn repeated_calls_uninitialized() {
    let mut first: u128 = 0;
    let mut second: u128 = 0;
    let write: fn(*mut (u8, u32, u64)) = write_tuple;
    write((&mut first as *mut u128).cast());
    write((&mut second as *mut u128).cast());
    let _read = second; // UB: This reads a padding byte.
}

#[kani::proof]
fn repeated_calls_initialized() {
    let mut value: u128 = 0;
    let write: fn(*mut (u8, u32, u64)) = write_tuple;
    write((&mut value as *mut u128).cast());
    write((&mut value as *mut u128).cast());
    value = 42;
    assert!(value == 42);
}
