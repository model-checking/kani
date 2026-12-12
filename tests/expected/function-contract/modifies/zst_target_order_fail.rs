// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! Check that a write outside `modifies` still fails when a zero-sized target comes first.
//! See https://github.com/model-checking/kani/issues/5029

#[kani::modifies(z, a)]
fn write_outside(z: &mut (), a: &mut u32, b: &mut u32) {
    let _ = z;
    *a = 1;
    *b = 2;
}

#[kani::proof_for_contract(write_outside)]
fn check_write_outside() {
    let (mut z, mut a, mut b) = ((), 0u32, 0u32);
    write_outside(&mut z, &mut a, &mut b);
}
