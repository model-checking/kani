// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! `build` is recursive, so Kani checks its contract by induction: it replaces the recursive call
//! with the contract, which havocs the return value with `kani::any()`. The return type does not
//! implement `kani::Arbitrary`, so Kani reports an error at the contract.

pub struct NoArbitrary(u32);

#[kani::requires(n < 5)]
#[kani::ensures(|r: &NoArbitrary| r.0 == n)]
fn build(n: u32) -> NoArbitrary {
    if n == 0 { NoArbitrary(0) } else { NoArbitrary(build(n - 1).0 + 1) }
}

#[kani::proof_for_contract(build)]
fn check_build() {
    let _ = build(kani::any());
}
