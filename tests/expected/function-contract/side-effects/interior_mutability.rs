// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! Clauses that change memory through interior mutability, a `static mut`, or an atomic static.

use std::cell::Cell;
use std::sync::atomic::{AtomicU32, Ordering};

#[kani::requires({ c.set(c.get() + 1); true })]
fn cell(c: &Cell<u8>) -> u8 {
    c.get()
}

#[kani::proof_for_contract(cell)]
fn cell_check() {
    let c = Cell::new(kani::any::<u8>() / 2);
    let _ = cell(&c);
}

#[kani::proof]
#[kani::stub_verified(cell)]
fn cell_replace() {
    let c = Cell::new(1);
    let _ = cell(&c);
    assert!(c.get() == 2);
}

static COUNT: AtomicU32 = AtomicU32::new(0);

#[kani::ensures(|_| { COUNT.fetch_add(1, Ordering::SeqCst); true })]
fn count() {}

#[kani::proof_for_contract(count)]
fn atomic_check() {
    count();
}

#[kani::proof]
#[kani::stub_verified(count)]
fn atomic_replace() {
    count();
    assert!(COUNT.load(Ordering::SeqCst) == 1);
}

static mut FLAG: bool = false;

#[kani::requires({ unsafe { FLAG = true }; true })]
fn flag() -> bool {
    unsafe { FLAG }
}

#[kani::proof]
fn static_mut_assert_mode() {
    assert!(flag());
}
