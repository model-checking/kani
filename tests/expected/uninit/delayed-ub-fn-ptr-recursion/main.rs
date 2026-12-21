// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks

//! The points-to analysis behind the delayed UB checks follows a call through a function pointer
//! into every function with as many parameters whose address the program takes. When one of them
//! is being analyzed, the call may be recursive: the analysis does not follow it there, and the
//! calls through function pointers that may reach it are unsupported. They used to stop
//! compilation with "Kani does not support memory initialization checks across recursive calls".
//! The harness makes a cast between pointees of different padding, so that the analysis runs.

fn countdown(n: u32) -> u32 {
    if n == 0 {
        0
    } else {
        let f: fn(u32) -> u32 = countdown;
        f(n - 1)
    }
}

#[kani::proof]
fn fn_ptr_recursion_unsupported() {
    let mut pair: (u8, u16) = (0, 0);
    unsafe { *(&raw mut pair as *mut u32) = 0 };
    let f: fn(u32) -> u32 = countdown;
    let n: u32 = kani::any_where(|n| *n < 3);
    assert_eq!(f(n), 0);
}
