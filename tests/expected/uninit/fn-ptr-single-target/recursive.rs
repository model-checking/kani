// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// compile-flags: --edition 2021
// kani-flags: -Z uninit-checks

//! A function that calls itself through a function pointer with a proven target is a recursive
//! call for the delayed UB analysis, which reports it as for a direct recursive call.

fn countdown(depth: u8) {
    if depth != 0 {
        let next: fn(u8) = countdown;
        next(depth - 1);
    }
}

#[kani::proof]
fn recursive_through_fn_ptr() {
    unsafe {
        let mut value: u128 = 0;
        countdown(1);
        let tuple = (&mut value as *mut u128).cast::<(u8, u32, u64)>();
        *tuple = (1, 2, 3);
        let _read = value;
    }
}
