// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! The contract replacement must havoc the `modifies` targets that the function may write, so
//! it evaluates the target expressions in the entry state, like the contract check does. Kani
//! used to evaluate and havoc the targets one after the other, so a target that depends on
//! another target (`&mut cells[*idx as usize]` after `idx`) was evaluated after that target was
//! havocked. The replacement then havocked the wrong cell and left the written one unchanged,
//! both in verified stubs and in the recursive calls of a contract check.

// The targets are in one attribute.
#[kani::modifies(idx, &mut cells[*idx as usize])]
#[kani::ensures(|_| *idx)]
fn select(idx: &mut bool, cells: &mut [u8; 2]) {
    cells[*idx as usize] = 1;
    *idx = true;
}

#[kani::proof_for_contract(select)]
fn check_select() {
    let mut idx = kani::any();
    let mut cells = kani::any();
    select(&mut idx, &mut cells);
}

// `select(false, ..)` writes `cells[0]`, so this assertion must fail.
#[kani::proof]
#[kani::stub_verified(select)]
fn stub_select() {
    let mut idx = false;
    let mut cells = [0u8; 2];
    select(&mut idx, &mut cells);
    assert!(cells[0] == 0, "select(false, ..) keeps cells[0]");
}

// The same targets in separate attributes.
#[kani::modifies(&mut cells[*idx as usize])]
#[kani::modifies(idx)]
#[kani::ensures(|_| *idx)]
fn select_separate(idx: &mut bool, cells: &mut [u8; 2]) {
    cells[*idx as usize] = 1;
    *idx = true;
}

#[kani::proof_for_contract(select_separate)]
fn check_select_separate() {
    let mut idx = kani::any();
    let mut cells = kani::any();
    select_separate(&mut idx, &mut cells);
}

#[kani::proof]
#[kani::stub_verified(select_separate)]
fn stub_select_separate() {
    let mut idx = false;
    let mut cells = [0u8; 2];
    select_separate(&mut idx, &mut cells);
    assert!(cells[0] == 0, "select_separate(false, ..) keeps cells[0]");
}

// The length of a slice target depends on another target.
#[kani::requires(*n <= 2)]
#[kani::modifies(n, &mut a[..(*n).min(2)])]
#[kani::ensures(|_| *n == 0)]
fn prefix(n: &mut usize, a: &mut [u8; 2]) {
    if *n >= 1 {
        a[0] = 1;
    }
    if *n >= 2 {
        a[1] = 1;
    }
    *n = 0;
}

#[kani::proof_for_contract(prefix)]
fn check_prefix() {
    let mut n = kani::any();
    let mut a = kani::any();
    prefix(&mut n, &mut a);
}

// The bound only matters if the length of the slice target is not known: the havoc of the
// slice is a loop over its elements.
#[kani::proof]
#[kani::stub_verified(prefix)]
#[kani::unwind(3)]
fn stub_prefix() {
    let mut n = 2;
    let mut a = [0u8; 2];
    prefix(&mut n, &mut a);
    assert!(a[0] == 0, "prefix(2, ..) keeps a[0]");
}

// The recursive call `rec(false, ..)` writes `inner_cells[0]`, so the postcondition is false.
#[kani::modifies(idx, &mut cells[*idx as usize])]
#[kani::ensures(|&r| !outer || !r)]
fn rec(outer: bool, idx: &mut bool, cells: &mut [u8; 2]) -> bool {
    if outer {
        let mut inner_idx = false;
        let mut inner_cells = [0u8; 2];
        rec(false, &mut inner_idx, &mut inner_cells);
        return inner_idx && inner_cells[0] != 0;
    }
    cells[*idx as usize] = 1;
    *idx = true;
    false
}

#[kani::proof_for_contract(rec)]
fn check_rec() {
    let mut idx = kani::any();
    let mut cells = kani::any();
    rec(kani::any(), &mut idx, &mut cells);
}
