// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! Check that Kani reports an error, instead of crashing, when a contract used as a verified
//! stub has a slice `modifies` target whose element type does not implement `kani::Arbitrary`.
//! The stub havocs every element, which requires `kani::Arbitrary`.

pub struct Meter {
    pub reading: u16,
}

#[kani::modifies(meters)]
#[kani::ensures(|_| meters.iter().all(|m| m.reading == 0))]
fn reset_all(meters: &mut [Meter]) {
    for m in meters.iter_mut() {
        m.reading = 0;
    }
}

#[kani::proof_for_contract(reset_all)]
fn check_reset_all() {
    let mut meters = [Meter { reading: kani::any() }, Meter { reading: kani::any() }];
    reset_all(&mut meters);
}

#[kani::proof]
#[kani::stub_verified(reset_all)]
fn use_reset_all() {
    let mut meters = [Meter { reading: 7 }, Meter { reading: 9 }];
    reset_all(&mut meters);
    assert!(meters[1].reading == 0);
}
