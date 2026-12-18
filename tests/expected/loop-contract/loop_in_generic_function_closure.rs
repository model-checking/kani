// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z loop-contracts

//! Check a loop contract in a generic function whose generic argument is a closure.
//! Control case of `loop_in_generic_function_fn_ptr.rs`.

#![feature(proc_macro_hygiene)]
#![feature(stmt_expr_attributes)]

fn countdown<T, F: FnMut(&T, &T) -> bool>(x: &T, is_less: &mut F, mut remaining: u8) -> u8 {
    // Calling the comparison before the loop keeps the loop free of calls.
    let _ = is_less(x, x);
    kani::assume(remaining <= 4);
    #[kani::loop_invariant(remaining <= 4)]
    #[kani::loop_modifies(&remaining)]
    #[kani::loop_decreases(remaining)]
    while remaining != 0 {
        remaining -= 1;
    }
    remaining
}

fn less(a: &u64, b: &u64) -> bool {
    a < b
}

#[kani::proof]
#[kani::unwind(6)]
fn closure_harness() {
    let x: u64 = kani::any();
    let mut is_less = |a: &u64, b: &u64| less(a, b);
    let remaining = countdown(&x, &mut is_less, kani::any());
    assert!(remaining == 0);
}
