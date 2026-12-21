// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! `reset_all` is recursive and modifies a slice, so the contract replacement havocs every
//! element of the slice with `kani::any()`. The element type does not implement
//! `kani::Arbitrary`, so Kani reports an error at the `modifies` clause.

pub struct Meter {
    pub reading: u16,
}

#[kani::modifies(meters)]
#[kani::ensures(|_| meters.iter().all(|m| m.reading == 0))]
fn reset_all(meters: &mut [Meter]) {
    if let Some((first, rest)) = meters.split_first_mut() {
        first.reading = 0;
        reset_all(rest);
    }
}

#[kani::proof_for_contract(reset_all)]
fn check_reset_all() {
    let mut meters = [Meter { reading: kani::any() }, Meter { reading: kani::any() }];
    reset_all(&mut meters);
}
