// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! Clauses that write the caller's memory with an intrinsic and restore it, which is not an
//! effect. The check of the intrinsic call creates temporaries in the block of the call: Kani
//! used to check the writes to those temporaries too, as writes to memory that existed before the
//! clause, and reported a false failure for `volatile_check` and `write_bytes_check`. The same
//! write without the restore is an effect.

#![feature(core_intrinsics)]
#![allow(internal_features)]

#[kani::requires(unsafe {
    let old = *p;
    core::intrinsics::volatile_store(p, 7);
    core::intrinsics::volatile_store(p, old);
    true
})]
fn volatile(p: *mut u8) -> u8 {
    unsafe { *p }
}

#[kani::requires(unsafe {
    let old = *p;
    core::intrinsics::write_bytes(p, 7, 1);
    core::intrinsics::write_bytes(p, old, 1);
    true
})]
fn write_bytes(p: *mut u8) -> u8 {
    unsafe { *p }
}

#[kani::requires(unsafe {
    core::intrinsics::volatile_store(p, 7);
    true
})]
fn volatile_effect(p: *mut u8) -> u8 {
    unsafe { *p }
}

#[kani::proof_for_contract(volatile)]
fn volatile_check() {
    let mut v: u8 = kani::any();
    volatile(&mut v);
}

#[kani::proof_for_contract(write_bytes)]
fn write_bytes_check() {
    let mut v: u8 = kani::any();
    write_bytes(&mut v);
}

#[kani::proof_for_contract(volatile_effect)]
fn volatile_effect_check() {
    let mut v = 0u8;
    volatile_effect(&mut v);
}
