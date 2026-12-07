// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! Regression test for https://github.com/model-checking/kani/issues/5005:
//! `stub_verified` with a slice `modifies` target whose element type does not
//! implement `kani::Arbitrary` must report a clean error instead of panicking
//! (`write_any_slice`).

pub struct S {
    pub x: u8,
}

#[kani::modifies(s)]
fn clear(s: &mut [S]) {
    if !s.is_empty() {
        s[0].x = 0;
    }
}

#[kani::proof_for_contract(clear)]
fn check_clear() {
    let mut arr = [S { x: kani::any() }];
    clear(&mut arr);
}

#[kani::proof]
#[kani::stub_verified(clear)]
fn use_clear() {
    let mut arr = [S { x: 1 }];
    clear(&mut arr);
}
