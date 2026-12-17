// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! Check that Kani reports an error, instead of crashing, when a contract used as a verified
//! stub has a `modifies` target whose type does not implement `kani::Arbitrary`. The stub havocs
//! the target, which requires `kani::Arbitrary`.

pub struct Meter {
    pub reading: u16,
}

#[kani::requires(m.reading < 1000)]
#[kani::modifies(m)]
#[kani::ensures(|_| m.reading > 0)]
fn bump(m: &mut Meter) {
    m.reading += 1;
}

#[kani::proof_for_contract(bump)]
fn check_bump() {
    let mut m = Meter { reading: kani::any() };
    bump(&mut m);
}

#[kani::proof]
#[kani::stub_verified(bump)]
fn use_bump() {
    let mut m = Meter { reading: 7 };
    bump(&mut m);
    assert!(m.reading > 0);
}
