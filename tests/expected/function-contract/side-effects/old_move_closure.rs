// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! A `move` postcondition closure takes the value that `old` saves. The value is never dropped,
//! since the program does not have it, so the postcondition does not free memory that it did not
//! allocate.

#[kani::ensures(move |r: &usize| old(v.clone()).len() == *r)]
fn len_move(v: &Vec<u8>) -> usize {
    v.len()
}

#[kani::proof_for_contract(len_move)]
fn len_move_check() {
    let v = vec![1u8, 2];
    let _ = len_move(&v);
}

#[kani::proof]
#[kani::stub_verified(len_move)]
fn len_move_replace() {
    let v = vec![1u8, 2];
    assert!(len_move(&v) == 2);
}
