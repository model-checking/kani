// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! Clauses that change nothing: they read through pointers, call pure helpers, and change
//! only memory that they create (temporaries, a `Vec`, an iterator). None of them fails the
//! clause effect check.

#[kani::requires(unsafe { *p } < 100)]
#[kani::ensures(|r: &u8| *r == unsafe { *p } + 1)]
unsafe fn read_ptr(p: *const u8) -> u8 {
    unsafe { *p + 1 }
}

#[kani::proof_for_contract(read_ptr)]
fn read_ptr_check() {
    let x: u8 = kani::any();
    let _ = unsafe { read_ptr(&raw const x) };
}

#[kani::proof]
#[kani::stub_verified(read_ptr)]
fn read_ptr_replace() {
    let x: u8 = 7;
    let r = unsafe { read_ptr(&raw const x) };
    assert!(r == 8 && x == 7);
}

fn is_small(x: u32) -> bool {
    x < 10
}

#[kani::requires(is_small(x) && { let v = vec![x, x + 1]; v.len() == 2 && v[1] == x + 1 })]
#[kani::ensures(|r: &u32| { let v: Vec<u32> = vec![*r; 2]; v[0] == x * 2 })]
fn double(x: u32) -> u32 {
    x * 2
}

#[kani::proof_for_contract(double)]
fn double_check() {
    let _ = double(kani::any());
}

#[kani::proof]
#[kani::stub_verified(double)]
fn double_replace() {
    assert!(double(3) == 6);
}

#[kani::requires(*p < 100 && { let mut it = [1u8, 2].iter(); it.next().is_some() })]
#[kani::modifies(p)]
#[kani::ensures(|_| old(*p) + 1 == *p)]
fn incr(p: &mut u32) {
    *p += 1;
}

#[kani::proof_for_contract(incr)]
fn incr_check() {
    let mut x: u32 = kani::any();
    incr(&mut x);
}

#[kani::proof]
#[kani::stub_verified(incr)]
fn incr_replace() {
    let mut x = 5;
    incr(&mut x);
    assert!(x == 6);
}

/// A plain harness: the contract of `double` is asserted around its body.
#[kani::proof]
fn double_assert_mode() {
    assert!(double(4) == 8);
}
