// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! A panic while Kani evaluates a contract clause is a failure of the clause, not the panic that
//! a `#[kani::should_panic]` harness expects, also without `-Z function-contracts`: by default,
//! Kani asserts the contract of a function that a harness calls. The program never evaluates the
//! clauses, so it does not panic: it reaches the read past the end of an array after the call,
//! which is undefined behavior. Kani used to report each of these harnesses as
//! `VERIFICATION:- SUCCESSFUL (encountered one or more panics as expected)`, since every
//! execution ended at the panic in the clause.

fn always() -> bool {
    true
}

/// Reads one element past the end of `a`.
fn read_past_end(a: &[u8; 2]) -> u8 {
    let p = a.as_ptr().wrapping_add(2);
    unsafe { *p }
}

#[kani::requires({ if always() { panic!("clause") }; true })]
fn checked(x: u8) -> u8 {
    x
}

#[kani::proof]
#[kani::should_panic]
fn requires_panics() {
    let a = [checked(1), 2];
    read_past_end(&a);
}

#[kani::ensures(|_| { if always() { panic!("clause") }; true })]
fn ensured(x: u8) -> u8 {
    x
}

#[kani::proof]
#[kani::should_panic]
fn ensures_panics() {
    let a = [ensured(1), 2];
    read_past_end(&a);
}

fn first(v: &[u8]) -> u8 {
    v[0]
}

#[kani::requires(first(v) < 10)]
fn length(v: &[u8]) -> usize {
    v.len()
}

#[kani::proof]
#[kani::should_panic]
fn requires_helper_index_out_of_bounds() {
    let a = [1u8, 2];
    let b = [length(&a[..0]) as u8, 2];
    read_past_end(&b);
}
