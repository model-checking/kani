// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// compile-flags: --edition 2021
// kani-flags: -Z uninit-checks

fn countdown(depth: u8) {
    if depth != 0 {
        let next: fn(u8) = countdown;
        next(depth - 1);
    }
}

#[kani::proof]
fn recursive_through_fn_ptr() {
    let mut value = 0u128;
    countdown(1);
    unsafe { *(&raw mut value).cast::<(u8, u32, u64)>() = (1, 2, 3) };
    let _read = value;
}
