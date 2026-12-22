// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! The contract replacement saves its `modifies` targets in locals that only the macro sees.
//! These locals used to share the names of the user's code, so an argument named like the first
//! target (`__kani_modifies_target_0`) resolved to that target: the replacement havocked `p`
//! twice and left the argument's target unchanged. A static named like the local that consumes
//! the arguments (`__kani_consumed_by_body`) made the contract fail to compile.
#![allow(non_snake_case, non_upper_case_globals)]

#[kani::modifies(p, __kani_modifies_target_0)]
fn write_both(p: &mut u8, __kani_modifies_target_0: &mut u8) {
    *p = 1;
    // A cast that also type-checks for the raw pointer the argument used to resolve to.
    unsafe { *(__kani_modifies_target_0 as *mut u8) = 2 };
}

#[kani::proof_for_contract(write_both)]
fn check_write_both() {
    let mut a = 0u8;
    let mut b = 0u8;
    write_both(&mut a, &mut b);
}

// `write_both` writes `b`, so this assertion must fail.
#[kani::proof]
#[kani::stub_verified(write_both)]
fn stub_write_both() {
    let mut a = 0u8;
    let mut b = 0u8;
    write_both(&mut a, &mut b);
    assert!(b == 0, "write_both keeps b");
}

static __kani_consumed_by_body: u8 = 0;

#[kani::requires(x < 100)]
#[kani::ensures(|r: &u8| *r == x + 1)]
fn add_one(x: u8) -> u8 {
    x + 1
}

#[kani::proof_for_contract(add_one)]
fn check_add_one() {
    add_one(kani::any());
}

#[kani::proof]
#[kani::stub_verified(add_one)]
fn stub_add_one() {
    assert!(add_one(1) == 2);
    assert!(__kani_consumed_by_body == 0);
}
