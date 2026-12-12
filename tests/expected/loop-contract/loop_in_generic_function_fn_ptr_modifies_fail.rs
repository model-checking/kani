// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z loop-contracts

//! Check that the modifies clause of a loop in a generic function whose generic argument is a
//! function pointer is checked: the loop writes a variable that is declared before the loop and
//! missing from the clause, so the assigns check for that variable fails.

#![feature(proc_macro_hygiene)]
#![feature(stmt_expr_attributes)]

fn countdown<T, F: FnMut(&T, &T) -> bool>(x: &T, is_less: &mut F, mut remaining: u8) -> u8 {
    // Calling the comparison before the loop keeps the loop free of calls.
    let _ = is_less(x, x);
    kani::assume(remaining <= 4);
    let mut last: u8 = 0;
    #[kani::loop_invariant(remaining <= 4)]
    #[kani::loop_modifies(&remaining)]
    #[kani::loop_decreases(remaining)]
    while remaining != 0 {
        // Bug: `last` is missing from the modifies clause.
        last = remaining;
        remaining -= 1;
    }
    let _ = last;
    remaining
}

fn less(a: &u64, b: &u64) -> bool {
    a < b
}

#[kani::proof]
#[kani::unwind(6)]
fn fn_ptr_wrong_modifies_harness() {
    let x: u64 = kani::any();
    let mut is_less: fn(&u64, &u64) -> bool = less;
    let remaining = countdown(&x, &mut is_less, kani::any());
    assert!(remaining == 0);
}
