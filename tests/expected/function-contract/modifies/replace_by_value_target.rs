// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! The contract replacement must havoc a `modifies` target that lies in the storage of an
//! argument passed by value, such as the `Cell` of a token. The replacement moves its arguments
//! into new locals (`let t = t;`) after it saves the targets. Kani used to havoc the targets of
//! the topmost `modifies` attribute after these moves, so the havoc wrote the moved-from
//! storage, and the postcondition and the drop of the argument saw its entry value. A verified
//! stub, or the recursive call in a contract check, then assumed a false postcondition.

use std::cell::Cell;

static mut SEEN: bool = false;

struct Tok(Cell<bool>);

impl Drop for Tok {
    fn drop(&mut self) {
        unsafe { SEEN = self.0.get() }
    }
}

// `modifies` is the topmost attribute.
#[kani::modifies(t.0.as_ptr())]
#[kani::ensures(|_| t.0.get())]
fn set_top(t: Tok) {
    t.0.set(true);
}

#[kani::proof_for_contract(set_top)]
fn check_set_top() {
    set_top(Tok(Cell::new(kani::any())));
}

// `set_top` drops its token holding `true`, so this assertion must fail.
#[kani::proof]
#[kani::stub_verified(set_top)]
fn stub_set_top() {
    set_top(Tok(Cell::new(false)));
    assert!(!unsafe { SEEN }, "set_top leaves SEEN false");
}

// `modifies` is below `ensures`.
#[kani::ensures(|_| t.0.get())]
#[kani::modifies(t.0.as_ptr())]
fn set_bottom(t: Tok) {
    t.0.set(true);
}

#[kani::proof_for_contract(set_bottom)]
fn check_set_bottom() {
    set_bottom(Tok(Cell::new(kani::any())));
}

#[kani::proof]
#[kani::stub_verified(set_bottom)]
fn stub_set_bottom() {
    set_bottom(Tok(Cell::new(false)));
    assert!(!unsafe { SEEN }, "set_bottom leaves SEEN false");
}

// Two `modifies` attributes: the topmost one and a lower one each name a target in an argument
// passed by value.
#[kani::modifies(a.0.as_ptr())]
#[kani::ensures(|_| a.0.get() && b.0.get())]
#[kani::modifies(b.0.as_ptr())]
fn set_both(a: Tok, b: Tok) {
    a.0.set(true);
    b.0.set(true);
}

#[kani::proof_for_contract(set_both)]
fn check_set_both() {
    set_both(Tok(Cell::new(kani::any())), Tok(Cell::new(kani::any())));
}

#[kani::proof]
#[kani::stub_verified(set_both)]
fn stub_set_both() {
    set_both(Tok(Cell::new(false)), Tok(Cell::new(false)));
    assert!(!unsafe { SEEN }, "set_both leaves SEEN false");
}

// `rec(false, t)` sets the cell of `t`, which is dropped holding `true`, so `rec(true, _)`
// returns `true` and the postcondition is false.
#[kani::modifies(t.0.as_ptr(), &raw mut SEEN)]
#[kani::ensures(|&r| !outer || !r)]
fn rec(outer: bool, t: Tok) -> bool {
    if outer {
        rec(false, Tok(Cell::new(false)));
        unsafe { SEEN }
    } else {
        t.0.set(true);
        false
    }
}

#[kani::proof_for_contract(rec)]
fn check_rec() {
    unsafe { SEEN = kani::any() };
    rec(kani::any(), Tok(Cell::new(kani::any())));
}
