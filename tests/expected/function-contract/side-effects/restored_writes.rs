// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! Clauses that write memory that they did not create, but restore it before they end: the
//! borrow flag of a `RefCell`, the strong count of an `Rc`, and a `Cell`. Verification is
//! single-threaded, so nothing can observe the intermediate values, and these are not effects.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[kani::requires(c.borrow().len() > 0)]
#[kani::ensures(|r: &u8| *r == c.borrow()[0])]
fn first(c: &RefCell<Vec<u8>>) -> u8 {
    // The body reads without borrowing: DFCC checks the writes of the body against its (empty)
    // `modifies` clause, and a borrow writes the flag.
    unsafe { (&*c.as_ptr())[0] }
}

#[kani::proof_for_contract(first)]
fn refcell_check() {
    let c = RefCell::new(vec![kani::any::<u8>()]);
    let _ = first(&c);
}

#[kani::proof]
#[kani::stub_verified(first)]
fn refcell_replace() {
    let c = RefCell::new(vec![3u8]);
    let r = first(&c);
    assert!(r == 3);
    assert!(c.try_borrow_mut().is_ok());
}

pub struct Flagged {
    v: u32,
    flag: Cell<bool>,
}

#[kani::requires({ let r2 = Rc::clone(&r); r2.v > 0 })]
#[kani::requires({ let old = r.flag.get(); r.flag.set(!old); r.flag.set(old); true })]
fn value(r: Rc<Flagged>) -> u32 {
    r.v
}

#[kani::proof_for_contract(value)]
fn rc_and_cell_check() {
    let r = Rc::new(Flagged { v: kani::any(), flag: Cell::new(kani::any()) });
    let _ = value(r);
}

#[kani::proof]
#[kani::stub_verified(value)]
fn rc_and_cell_replace() {
    let r = Rc::new(Flagged { v: 4, flag: Cell::new(true) });
    let r1 = Rc::clone(&r);
    let _ = value(r1);
    assert!(Rc::strong_count(&r) == 1 && r.flag.get());
}
