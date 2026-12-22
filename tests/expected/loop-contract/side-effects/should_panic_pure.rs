// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z loop-contracts

//! Twins of `should_panic.rs` whose loop contract expressions do not panic: the code after the
//! loop panics instead, as it does when the program runs, so each `#[kani::should_panic]` harness
//! verifies.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

/// Indexes one element past the end of `a`, which panics.
fn index_past_end(a: &[u8; 2]) -> u8 {
    let k: usize = std::hint::black_box(2);
    a[k]
}

#[kani::proof]
#[kani::should_panic]
fn on_entry_body_panics() {
    let a = [1u8, 2];
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 2 && on_entry(a[0]) == 1)]
    while i < 2 {
        i += 1;
    }
    index_past_end(&a);
}

#[kani::proof]
#[kani::should_panic]
fn prev_body_panics() {
    let a = [1u8, 2];
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 2 && prev(i) < i)]
    while i < 2 {
        i += 1;
    }
    index_past_end(&a);
}

#[kani::proof]
#[kani::should_panic]
fn loop_modifies_body_panics() {
    let a = [1u8, 2];
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 2)]
    #[kani::loop_modifies(&i)]
    while i < 2 {
        i += 1;
    }
    index_past_end(&a);
}

#[kani::proof]
#[kani::should_panic]
fn loop_decreases_body_panics() {
    let a = [1u8, 2];
    let mut i: u8 = 2;
    #[kani::loop_invariant(i <= 2)]
    #[kani::loop_decreases(i)]
    while i > 0 {
        i -= 1;
    }
    index_past_end(&a);
}

#[kani::proof]
#[kani::should_panic]
fn invariant_body_panics() {
    let a = [1u8, 2];
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 2 && a[1] == 2 && 1 / a[0] == 1)]
    while i < 2 {
        i += 1;
    }
    index_past_end(&a);
}
