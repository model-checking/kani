// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks

//! The points-to analysis follows a call through a function pointer into its target: a target
//! that reads its own value after a direct helper wrote padding into it, and a target that
//! returns an alias to the written value, which the caller reads.

/// Write a value with padding bytes over the `u128` behind `ptr`.
#[inline(never)]
fn write_padded(ptr: *mut u128) {
    unsafe { *(ptr as *mut (u8, u32, u64)) = (4, 4, 4) };
}

fn read_own() -> u128 {
    let mut value: u128 = 0;
    write_padded(&raw mut value);
    value // UB: This reads a padding byte.
}

fn write_and_return(value: &mut u128) -> &mut u128 {
    write_padded(value as *mut u128);
    value
}

#[kani::proof]
fn callee_reads_own() {
    let read: fn() -> u128 = read_own;
    let _read = read();
}

#[kani::proof]
fn returned_alias_late_read() {
    let mut value: u128 = 0;
    let write: fn(&mut u128) -> &mut u128 = write_and_return;
    let alias = write(&mut value);
    let _read: u128 = *alias; // UB: This reads a padding byte.
}
