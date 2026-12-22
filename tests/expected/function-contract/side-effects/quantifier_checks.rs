// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zquantifiers -Zstubbing

//! The predicate of a quantifier in a clause must be defined and must not assume, for every value
//! of its range, like the rest of the code that a clause runs. The quantified expression keeps
//! the value of the predicate but not its checks, so Kani used to report
//! `VERIFICATION:- SUCCESSFUL` for `divide_check`, `assert_check` and `assume_check`: a division
//! by zero, a failed `assert!` and a `kani::assume` in the predicate went unnoticed.

#[kani::requires(kani::forall!(|i in (0, 2)| { let _ = 1u32 / x; true }))]
fn divide(x: u32) -> u32 {
    x
}

#[kani::requires(kani::forall!(|i in (0, 2)| { assert!(x > 0); true }))]
fn asserts(x: u32) -> u32 {
    x
}

#[kani::requires(kani::forall!(|i in (0, 2)| { kani::assume(x <= 5); true }))]
fn assumes(x: u32) -> u32 {
    x
}

// A predicate that is defined on its range.
#[kani::requires(kani::forall!(|i in (0, 4)| a[i as usize] < 10))]
#[kani::requires(kani::exists!(|i in (1, 4)| 12 % i == 0))]
#[kani::ensures(|r| *r < 10)]
fn first(a: [u8; 4]) -> u8 {
    a[0]
}

#[kani::proof_for_contract(divide)]
fn divide_check() {
    divide(kani::any());
}

#[kani::proof_for_contract(asserts)]
fn assert_check() {
    asserts(kani::any());
}

#[kani::proof_for_contract(assumes)]
fn assume_check() {
    assumes(kani::any());
}

#[kani::proof_for_contract(first)]
fn defined_check() {
    first(kani::any());
}
