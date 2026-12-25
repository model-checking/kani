// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! A clause that calls a function replaced by its contract. The replacement assumes the
//! callee's postcondition about its fresh result, which is not an assumption of the clause.

#[kani::ensures(|r: &u32| *r < 10)]
fn small(x: u32) -> u32 {
    x % 10
}

#[kani::proof_for_contract(small)]
fn small_check() {
    let _ = small(kani::any());
}

#[kani::requires(small(x) < 10)]
fn uses(x: u32) -> u32 {
    x
}

#[kani::proof]
#[kani::stub_verified(small)]
#[kani::stub_verified(uses)]
fn uses_replace() {
    let _ = uses(kani::any());
}

#[kani::proof_for_contract(uses)]
#[kani::stub_verified(small)]
fn uses_check() {
    let _ = uses(kani::any());
}
