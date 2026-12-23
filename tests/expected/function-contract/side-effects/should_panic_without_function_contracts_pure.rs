// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Twins of `should_panic_without_function_contracts.rs` whose clauses do not panic: the function
//! or the code after the call panics instead, as it does when the program runs, so each
//! `#[kani::should_panic]` harness verifies.

/// Indexes one element past the end of `a`, which panics.
fn index_past_end(a: &[u8; 2]) -> u8 {
    let k: usize = std::hint::black_box(2);
    a[k]
}

#[kani::requires(x < 10)]
fn checked(x: u8) -> u8 {
    x
}

#[kani::proof]
#[kani::should_panic]
fn after_requires_panics() {
    let a = [checked(1), 2];
    index_past_end(&a);
}

#[kani::ensures(|r: &u8| *r == x)]
fn ensured(x: u8) -> u8 {
    x
}

#[kani::proof]
#[kani::should_panic]
fn after_ensures_panics() {
    let a = [ensured(1), 2];
    index_past_end(&a);
}

fn first(v: &[u8]) -> u8 {
    v[0]
}

#[kani::requires(first(v) < 10)]
fn first_past_end(v: &[u8; 2]) -> u8 {
    index_past_end(v)
}

#[kani::proof]
#[kani::should_panic]
fn body_panics() {
    let a = [1u8, 2];
    first_past_end(&a);
}
