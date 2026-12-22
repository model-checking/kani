// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! A `?` in a precondition would return from the code that checks the contract before the body
//! runs, so the proof would not check the body where `c` is `None`, where it panics.

#[kani::requires(c? || true)]
#[kani::ensures(|r: &Option<u8>| r.is_some())]
fn f(c: Option<bool>) -> Option<u8> {
    let v: [u8; 1] = [7];
    let i = if c.is_none() { 1 } else { 0 };
    Some(v[i])
}

#[kani::proof_for_contract(f)]
fn check_f() {
    let _ = f(kani::any());
}
