// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! Contract clauses bind their result with an assignment before calling `clause_effects_check`,
//! so temporaries created while evaluating a clause drop inside the bracket:
//! - a temporary whose destructor mutates state fails with
//!   `contract clause changes memory that it did not allocate`;
//! - a temporary whose destructor restores memory before dropping (such as `RefCell::borrow`) is
//!   accepted.

use std::cell::RefCell;
use std::ops::Deref;

static mut DATA: u8 = 0;
static mut READY: bool = false;

struct Guard;

impl Deref for Guard {
    type Target = u8;
    fn deref(&self) -> &u8 {
        unsafe { &*(&raw const DATA) }
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        unsafe { READY = true };
    }
}

impl Guard {
    fn check(&self) -> bool {
        true
    }
}

#[kani::modifies((&*Guard as *const u8))]
#[kani::ensures(|r| *r)]
fn modifies_temporary_effect() -> bool {
    unsafe {
        DATA = 1;
        READY
    }
}

#[kani::proof_for_contract(modifies_temporary_effect)]
fn check_modifies_temporary_effect() {
    unsafe { READY = false };
    let _ = modifies_temporary_effect();
}

#[kani::modifies((&**cell.borrow() as *const u8))]
fn modifies_refcell_temporary(cell: &RefCell<Box<u8>>) -> u8 {
    7
}

#[kani::proof_for_contract(modifies_refcell_temporary)]
fn check_modifies_refcell_temporary() {
    let _ = modifies_refcell_temporary(&RefCell::new(Box::new(1)));
}

#[kani::proof]
#[kani::stub_verified(modifies_refcell_temporary)]
fn stub_modifies_refcell_temporary() {
    let _ = modifies_refcell_temporary(&RefCell::new(Box::new(1)));
}

#[kani::requires(Guard.check())]
fn requires_temporary_effect() {}

#[kani::proof_for_contract(requires_temporary_effect)]
fn check_requires_temporary_effect() {
    unsafe { READY = false };
    requires_temporary_effect();
}

#[kani::requires(*cell.borrow() == 1)]
fn requires_refcell_temporary(cell: &RefCell<u8>) -> u8 {
    1
}

#[kani::proof_for_contract(requires_refcell_temporary)]
fn check_requires_refcell_temporary() {
    let _ = requires_refcell_temporary(&RefCell::new(1));
}

#[kani::proof]
#[kani::stub_verified(requires_refcell_temporary)]
fn stub_requires_refcell_temporary() {
    let _ = requires_refcell_temporary(&RefCell::new(1));
}
