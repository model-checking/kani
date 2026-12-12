// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! Check that a zero-sized `modifies` target does not shift the targets after it.
//! See https://github.com/model-checking/kani/issues/5029

#[kani::modifies(z, a)]
fn zst_first(z: &mut (), a: &mut u32) {
    let _ = z;
    *a = 1;
}

#[kani::modifies(a, z, b)]
fn zst_middle(a: &mut u32, z: &mut (), b: &mut u32) {
    let _ = z;
    *a = 1;
    *b = 2;
}

#[kani::proof_for_contract(zst_first)]
fn check_zst_first() {
    let (mut z, mut a) = ((), 0u32);
    zst_first(&mut z, &mut a);
}

#[kani::proof_for_contract(zst_middle)]
fn check_zst_middle() {
    let (mut a, mut z, mut b) = (0u32, (), 0u32);
    zst_middle(&mut a, &mut z, &mut b);
}
