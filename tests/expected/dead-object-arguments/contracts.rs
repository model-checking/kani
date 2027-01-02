// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Zfunction-contracts -Zstubbing

//! Checks that ending the lifetime of parameters when a function returns works with contracts:
//! checking and stubbing functions that take the address of their parameters verifies, and a
//! pointer to a parameter that the checked function returns is dangling after the call.

#[kani::requires(v < 100)]
#[kani::ensures(|r: &u32| *r == v + 1)]
fn plus_one(v: u32) -> u32 {
    let p = &raw const v;
    (unsafe { *p }) + 1
}

#[kani::proof_for_contract(plus_one)]
fn check_plus_one() {
    plus_one(kani::any());
}

#[kani::proof]
#[kani::stub_verified(plus_one)]
fn stub_plus_one() {
    assert_eq!(plus_one(5), 6);
}

#[kani::modifies(dst)]
#[kani::ensures(|_| *dst == v)]
fn store(dst: &mut u32, v: u32) {
    let p = &raw const v;
    *dst = unsafe { *p };
}

#[kani::proof_for_contract(store)]
fn check_store() {
    let mut x = 0;
    store(&mut x, kani::any());
}

#[kani::proof]
#[kani::stub_verified(store)]
fn stub_store() {
    let mut x = 0;
    store(&mut x, 5);
    assert_eq!(x, 5);
}

#[kani::requires(n < 5)]
#[kani::ensures(|r: &u32| *r == n)]
#[kani::recursion]
fn count(n: u32) -> u32 {
    let p = &raw const n;
    if (unsafe { *p }) == 0 { 0 } else { count(n - 1) + 1 }
}

#[kani::proof_for_contract(count)]
fn check_count() {
    count(kani::any());
}

#[kani::ensures(|_| true)]
fn addr_of_param(v: u32) -> *const u32 {
    &raw const v
}

#[kani::proof_for_contract(addr_of_param)]
fn check_addr_of_param_then_read() {
    let p = addr_of_param(kani::any());
    let _v = unsafe { *p };
}
