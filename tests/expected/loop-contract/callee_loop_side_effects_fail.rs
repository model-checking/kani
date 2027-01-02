// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z loop-contracts

//! Call-site `#[kani::loop_invariant]` and `#[kani::loop_modifies]` clauses must
//! be checked by `ClauseEffectPass` for memory writes, assumptions, and panics.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

#[inline(never)]
fn set1(p: *mut u8) -> bool {
    unsafe { *p = 1 };
    true
}

#[kani::proof]
fn fold_invariant_raw_write() {
    let mut x = 0u8;
    let p = &raw mut x;
    #[kani::loop_invariant(|acc: &u64| *acc <= 2 && set1(p))]
    let _acc: u64 = (0..2u64).fold(0u64, |acc, _| if acc < 2 { acc + 1 } else { acc });
    assert!(x == 1);
}

#[kani::proof]
fn for_each_invariant_raw_write() {
    let mut x = 0u8;
    let p = &raw mut x;
    let mut acc: u64 = 0;
    #[kani::loop_invariant(acc <= 2 && set1(p))]
    (0..2u64).for_each(|_| {
        if acc < 2 {
            acc += 1;
        }
    });
    assert!(x == 1);
}

#[kani::proof]
fn fold_invariant_assume() {
    #[kani::loop_invariant(|acc: &u64| {
        kani::assume(*acc <= 2);
        *acc <= 2
    })]
    let acc: u64 = (0..2u64).fold(0u64, |acc, _| acc + 1);
    assert!(acc <= 2);
}

#[kani::proof]
fn for_each_invariant_panic() {
    let mut acc: u64 = 0;
    #[kani::loop_invariant({
        if acc == 1 {
            panic!("boom");
        }
        acc <= 2
    })]
    (0..2u64).for_each(|_| {
        if acc < 2 {
            acc += 1;
        }
    });
    assert!(acc <= 2);
}

#[kani::proof]
fn for_each_modifies_raw_write() {
    let mut x = 0u8;
    let p = &raw mut x;
    let mut acc: u64 = 0;
    #[kani::loop_modifies({
        set1(p);
        &acc
    })]
    #[kani::loop_invariant(acc <= 2)]
    (0..2u64).for_each(|_| {
        if acc < 2 {
            acc += 1;
        }
    });
    assert!(x == 1);
}
