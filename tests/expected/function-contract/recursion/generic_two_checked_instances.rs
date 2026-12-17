// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! A harness may check the contract of only one instance of a generic function: Kani checks
//! the `modifies` clause (the frame) of one instance per harness. Kani used to accept this
//! harness and check the frame of one of the two instances only, so the forbidden write of the
//! other instance was not reported.

#[kani::ensures(|_| true)]
fn f<const I: u8>(p: &mut u8, bad: u8) {
    if I == bad {
        *p = 1;
    }
}

#[kani::proof_for_contract(f)]
fn both() {
    let mut p = 0;
    f::<1>(&mut p, 1);
    f::<2>(&mut p, 1);
}
