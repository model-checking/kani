// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! Kani only uses the contract replacement for the function under verification if it may be
//! recursive, so the contract of a non-recursive function whose return type or `modifies`
//! target does not implement `kani::Arbitrary` can be checked, and a wrong contract still fails.

pub struct NoArbitrary(u32);

#[kani::ensures(|r: &NoArbitrary| r.0 == x)]
fn wrap(x: u32) -> NoArbitrary {
    NoArbitrary(x)
}

#[kani::proof_for_contract(wrap)]
fn check_wrap() {
    let _ = wrap(kani::any());
}

#[kani::modifies(w)]
#[kani::ensures(|_| w.0 == old(w.0) / 2)]
fn halve(w: &mut NoArbitrary) {
    w.0 /= 2;
}

#[kani::proof_for_contract(halve)]
fn check_halve() {
    let mut w = NoArbitrary(kani::any());
    halve(&mut w);
}

#[kani::requires(y != 0)]
#[kani::ensures(|r| *r < x)]
fn div(x: u32, y: u32) -> u32 {
    x / y
}

#[kani::proof_for_contract(div)]
fn check_div() {
    let _ = div(kani::any(), kani::any());
}
