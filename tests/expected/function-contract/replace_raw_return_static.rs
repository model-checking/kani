// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// Test that a stub's raw pointer result reaches a static that only the postcondition names.
// kani-flags: -Zfunction-contracts -Zstubbing -Zunstable-options --no-assert-contracts

use std::sync::atomic::{AtomicU8, Ordering};

static mut COUNT: u32 = 23;
static FLAG: AtomicU8 = AtomicU8::new(1);
static mut TABLE: [u64; 4] = [0; 4];

#[kani::ensures(|r| *r == &raw mut COUNT)]
fn count() -> *mut u32 {
    &raw mut COUNT
}

#[kani::ensures(|r| *r == &raw const FLAG)]
fn flag() -> *const AtomicU8 {
    &raw const FLAG
}

#[kani::requires(i < 4)]
#[kani::ensures(|r| *r == (&raw mut TABLE as *mut u64).wrapping_add(i))]
fn slot(i: usize) -> *mut u64 {
    (&raw mut TABLE as *mut u64).wrapping_add(i)
}

#[kani::ensures(|r| r.0 == &raw mut COUNT && r.1 == &raw const FLAG)]
fn both() -> (*mut u32, *const AtomicU8) {
    (&raw mut COUNT, &raw const FLAG)
}

#[kani::proof_for_contract(count)]
fn check_count() {
    let _ = count();
}

#[kani::proof_for_contract(flag)]
fn check_flag() {
    let _ = flag();
}

#[kani::proof_for_contract(slot)]
fn check_slot() {
    let _ = slot(kani::any());
}

#[kani::proof_for_contract(both)]
fn check_both() {
    let _ = both();
}

#[kani::proof]
#[kani::stub_verified(count)]
fn replace_read_static() {
    let r = count();
    kani::assert(unsafe { *r } == 23, "stub_verified: the read through the result sees the static");
}

#[kani::proof]
#[kani::stub_verified(count)]
fn replace_write_static() {
    let r = count();
    unsafe { *r = 5 };
    let value = unsafe { *(&raw const COUNT) };
    kani::assert(value == 5, "stub_verified: the write through the result reaches the static");
}

#[kani::proof]
#[kani::stub_verified(flag)]
fn replace_store_interior_mutable_static() {
    let r = flag();
    unsafe { (*r).store(7, Ordering::Relaxed) };
    kani::assert(
        FLAG.load(Ordering::Relaxed) == 7,
        "stub_verified: the store through the result reaches the static",
    );
}

#[kani::proof]
#[kani::stub_verified(slot)]
fn replace_write_static_array() {
    let i: usize = kani::any_where(|i| *i < 4);
    let r = slot(i);
    unsafe { *r = 9 };
    let table = unsafe { *(&raw const TABLE) };
    kani::assert(table[i] == 9, "stub_verified: the write reaches the selected element");
    kani::cover!(i == 3, "stub_verified: the last element can be selected");
}

#[kani::proof]
#[kani::stub_verified(both)]
fn replace_tuple_of_statics() {
    let (count, flag) = both();
    unsafe { *count = 6 };
    unsafe { (*flag).store(8, Ordering::Relaxed) };
    let value = unsafe { *(&raw const COUNT) };
    kani::assert(
        value == 6 && FLAG.load(Ordering::Relaxed) == 8,
        "stub_verified: the writes through both fields reach the statics",
    );
}

#[kani::proof]
#[kani::stub_verified(count)]
fn replace_write_static_keeps_old_value() {
    let r = count();
    unsafe { *r = 5 };
    let value = unsafe { *(&raw const COUNT) };
    // The write reaches the static, so this assertion must fail.
    kani::assert(value == 23, "stub_verified: the static keeps its old value");
}
