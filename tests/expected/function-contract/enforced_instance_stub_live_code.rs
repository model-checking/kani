// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! Kani picks the instance of the function under verification whose frame it enforces on the
//! call graph of the harness. It leaves out most of the calls that a verified stub makes in its
//! contract clauses and in its original body, which never runs, since none of them can start a
//! check (the rule is approximate, see #5350).
//! But the replacement of a verified stub also runs code outside its clauses: the
//! `Arbitrary::any` of its return value and of its `modifies` targets, and the drop of the
//! arguments that it takes by value. A function pointer that a clause creates can also be
//! called later. A call to the function under verification there starts a check, so Kani must
//! count it. It used to leave out all the code of a verified stub, so it enforced the dead
//! `set::<A>`, and these harnesses, which only check `set::<B>`, failed. They verify on main.
//! `two_checks` checks two instances: Kani warns about it, and it fails.

trait Pick {
    const ID: u8;
}

struct A;
struct B;

impl Pick for A {
    const ID: u8 = 1;
}

impl Pick for B {
    const ID: u8 = 2;
}

#[kani::modifies(p)]
#[kani::ensures(|_| *p == T::ID)]
fn set<T: Pick>(p: &mut u8) {
    *p = T::ID;
}

// A path to `set::<A>`, 8 calls away, that the harnesses below never take.
fn e1(p: &mut u8) {
    e2(p)
}
fn e2(p: &mut u8) {
    e3(p)
}
fn e3(p: &mut u8) {
    e4(p)
}
fn e4(p: &mut u8) {
    e5(p)
}
fn e5(p: &mut u8) {
    e6(p)
}
fn e6(p: &mut u8) {
    e7(p)
}
fn e7(p: &mut u8) {
    set::<A>(p)
}

fn dead_a() {
    let mode: u8 = kani::any();
    kani::assume(mode == 0);
    if mode == 1 {
        let mut p = 0;
        e1(&mut p);
    }
}

// The return value of a verified stub.
struct V(u8);

impl kani::Arbitrary for V {
    fn any() -> V {
        let mut p: u8 = kani::any();
        set::<B>(&mut p);
        V(p)
    }
}

#[kani::ensures(|_: &V| true)]
fn make_v() -> V {
    V(0)
}

#[kani::proof_for_contract(make_v)]
fn make_v_check() {
    let _ = make_v();
}

#[kani::proof_for_contract(set)]
#[kani::stub_verified(make_v)]
fn return_value() {
    dead_a();
    let _ = make_v();
}

// A `modifies` target of a verified stub.
struct W(u8);

impl kani::Arbitrary for W {
    fn any() -> W {
        let mut p: u8 = kani::any();
        set::<B>(&mut p);
        W(p)
    }
}

#[kani::modifies(w)]
fn touch(w: &mut W) {
    w.0 = 1;
}

#[kani::proof_for_contract(touch)]
fn touch_check() {
    let mut w = W(kani::any());
    touch(&mut w);
}

#[kani::proof_for_contract(set)]
#[kani::stub_verified(touch)]
fn modifies_target() {
    dead_a();
    let mut w = W(0);
    touch(&mut w);
}

// An argument that a verified stub takes by value.
struct D;

impl Drop for D {
    fn drop(&mut self) {
        let mut p: u8 = kani::any();
        set::<B>(&mut p);
    }
}

#[kani::requires(true)]
fn take(_d: D) {}

#[kani::proof_for_contract(take)]
fn take_check() {
    take(D);
}

#[kani::proof_for_contract(set)]
#[kani::stub_verified(take)]
fn argument_drop() {
    dead_a();
    take(D);
}

// A function pointer that the precondition of a verified stub stores, and the harness calls.
// Storing it is a side effect of the precondition, which fails the clause effect check (#3213):
// `store_check` and `clause_fn_pointer` fail for it. The store still happens, so
// `clause_fn_pointer` still checks that Kani picks `set::<B>`, which the harness calls through
// the stored pointer.
static mut SET_FP: Option<fn(&mut u8)> = None;

fn stash_set() -> bool {
    unsafe { SET_FP = Some(set::<B>) };
    true
}

#[kani::requires(stash_set())]
fn store() {}

#[kani::proof_for_contract(store)]
fn store_check() {
    store();
}

#[kani::proof_for_contract(set)]
#[kani::stub_verified(store)]
fn clause_fn_pointer() {
    dead_a();
    store();
    let mut p = 0;
    if let Some(f) = unsafe { SET_FP } {
        f(&mut p);
    }
}

// `set::<A>` runs first, then the return value of `make_v` checks `set::<B>`.
#[kani::proof_for_contract(set)]
#[kani::stub_verified(make_v)]
fn two_checks() {
    let mut p = 0;
    set::<A>(&mut p);
    let _ = make_v();
}
