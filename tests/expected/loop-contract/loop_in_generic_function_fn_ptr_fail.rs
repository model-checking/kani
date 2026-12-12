// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z loop-contracts

//! Check that the decreases clause of a loop in a generic function whose generic argument is a
//! function pointer is checked: the measure increases, so the decreases check fails, while the
//! loop invariant holds and nothing overflows.

#![feature(proc_macro_hygiene)]
#![feature(stmt_expr_attributes)]

fn countup<T, F: FnMut(&T, &T) -> bool>(x: &T, is_less: &mut F, mut remaining: u8) -> u8 {
    // Calling the comparison before the loop keeps the loop free of calls.
    let _ = is_less(x, x);
    kani::assume(remaining <= 4);
    #[kani::loop_invariant(remaining <= 4)]
    #[kani::loop_modifies(&remaining)]
    #[kani::loop_decreases(remaining)]
    while remaining < 4 {
        // Bug: the measure increases instead of decreasing.
        remaining += 1;
    }
    remaining
}

fn less(a: &u64, b: &u64) -> bool {
    a < b
}

#[kani::proof]
#[kani::unwind(6)]
fn fn_ptr_wrong_decreases_harness() {
    let x: u64 = kani::any();
    let mut is_less: fn(&u64, &u64) -> bool = less;
    let remaining = countup(&x, &mut is_less, kani::any());
    assert!(remaining == 4);
}
