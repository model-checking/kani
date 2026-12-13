// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

#[inline(never)]
fn write_padded(ptr: *mut u128) {
    unsafe { *(ptr as *mut (u8, u32, u64)) = (4, 4, 4) };
}

pub fn via_fn_ptr() -> u128 {
    let mut value: u128 = 0;
    let f: fn(*mut u128) = write_padded;
    f(&raw mut value);
    value
}

pub fn other_function() -> u8 {
    7
}
