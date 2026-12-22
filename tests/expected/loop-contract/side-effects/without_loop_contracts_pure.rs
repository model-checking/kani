// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Loop contract expressions without effects, verified without `-Z loop-contracts`: the clause
//! effect check, which also runs without the option, accepts them, including reads through
//! pointers and calls of helpers that only write their own locals.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

#[inline(never)]
fn count_below(p: *const u8, limit: u8) -> u8 {
    let mut n = 0u8;
    let mut k = 0u8;
    while k < limit {
        if unsafe { *p } > k {
            n += 1;
        }
        k += 1;
    }
    n
}

#[kani::proof]
fn on_entry_read() {
    let x = 1u8;
    let q = &raw const x;
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 2 && on_entry(count_below(q, 2)) == 1)]
    while i < 2 {
        i += 1;
    }
    assert!(x == 1 && i == 2);
}

#[kani::proof]
fn prev_read() {
    let x = 1u8;
    let q = &raw const x;
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 2 && prev(i + unsafe { *q }) == i)]
    while i < 2 {
        i += 1;
    }
    assert!(x == 1 && i == 2);
}

#[kani::proof]
fn loop_modifies_targets() {
    let mut a = [0u8; 4];
    let mut i: usize = 0;
    #[kani::loop_invariant(i <= 4)]
    #[kani::loop_modifies(&i, &mut a[..])]
    while i < 4 {
        a[i] = 1;
        i += 1;
    }
    assert!(a == [1u8; 4]);
}

#[kani::proof]
fn loop_decreases_measure() {
    let mut i: u8 = 2;
    #[kani::loop_invariant(i <= 2)]
    #[kani::loop_decreases({ let m = i; m })]
    while i > 0 {
        i -= 1;
    }
    assert!(i == 0);
}
