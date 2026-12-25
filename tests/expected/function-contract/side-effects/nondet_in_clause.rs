// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! A clause may create nondeterministic values: they cannot change the state of the program.
//! The assumptions of `kani::any::<char>()` only constrain the value that it creates.

#[kani::requires({ let c: char = kani::any(); c.len_utf8() <= 4 })]
#[kani::ensures(|r: &u8| { let k: u8 = kani::any(); *r == x || k == k })]
fn id(x: u8) -> u8 {
    x
}

#[kani::proof_for_contract(id)]
fn nondet_check() {
    let _ = id(kani::any());
}

#[kani::proof]
#[kani::stub_verified(id)]
fn nondet_replace() {
    let _ = id(1);
}
