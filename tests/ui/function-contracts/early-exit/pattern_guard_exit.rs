// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! A `?` in the guard of a `matches!` pattern, outside of a closure, leaves the clause.

fn helper(x: u8) -> Option<u8> {
    x.checked_sub(1)
}

#[kani::requires(matches!(Some(x), Some(v) if helper(v)? > 0))]
fn f(x: u8) -> Option<u8> {
    Some(x)
}

#[kani::proof_for_contract(f)]
fn check() {
    let _ = f(kani::any());
}
