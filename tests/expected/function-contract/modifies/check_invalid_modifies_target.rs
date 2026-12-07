// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! Regression test for https://github.com/model-checking/kani/issues/5005:
//! `stub_verified` with a `modifies` target whose type does not implement
//! `kani::Arbitrary` must report a clean error instead of panicking in
//! reachability (`write_any_slim`).

pub struct S {
    pub x: u8,
}

#[kani::modifies(s)]
#[kani::ensures(|_| s.x == 1)]
fn set(s: &mut S) {
    s.x = 1;
}

#[kani::proof_for_contract(set)]
fn check_set() {
    let mut s = S { x: kani::any() };
    set(&mut s);
}

#[kani::proof]
#[kani::stub_verified(set)]
fn use_set() {
    let mut s = S { x: 0 };
    set(&mut s);
    assert!(s.x == 1);
}
