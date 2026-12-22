// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! A `?` in a precondition would return `None` from the replacement of `f` before its
//! postcondition, so a caller would see a result that the contract does not allow.

#[kani::requires(c? || true)]
#[kani::ensures(|r: &Option<u8>| r.is_some())]
fn f(c: Option<bool>) -> Option<u8> {
    let _ = c;
    Some(1)
}

#[kani::proof_for_contract(f)]
fn check_f() {
    let _ = f(kani::any());
}

#[kani::proof]
#[kani::stub_verified(f)]
fn caller() {
    assert!(f(None).is_none());
}
