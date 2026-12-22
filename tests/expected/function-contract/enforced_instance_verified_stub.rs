// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! Kani enforces the frame of the instance of the function under verification that the harness
//! reaches by the fewest calls on its call graph. The code of a verified stub never starts a
//! check: the harness runs its contract, whose clauses do not start a check, instead of its
//! body. Kani used to count that code, so an instance that only a verified stub reaches could be
//! the nearest and get enforced, and the real check failed. Each harness here checks only
//! `set::<B>`, which respects its frame, so it verifies, as on main.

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

fn set_a_ok(x: u8) -> bool {
    let mut p = x;
    set::<A>(&mut p);
    p == 1
}

// The precondition of `in_clause` calls `set::<A>`.
#[kani::requires(set_a_ok(x))]
#[kani::ensures(|&r| r == x)]
fn in_clause(x: u8) -> u8 {
    x
}

#[kani::proof_for_contract(in_clause)]
fn in_clause_check() {
    in_clause(kani::any());
}

// The body of `in_body` calls `set::<A>`. As a verified stub, the body never runs.
#[kani::requires(x < 100)]
#[kani::ensures(|&r| r == x)]
fn in_body(x: u8) -> u8 {
    let mut p = x;
    set::<A>(&mut p);
    x
}

#[kani::proof_for_contract(in_body)]
fn in_body_check() {
    in_body(kani::any());
}

fn d1(p: &mut u8) {
    d2(p)
}

fn d2(p: &mut u8) {
    d3(p)
}

fn d3(p: &mut u8) {
    d4(p)
}

fn d4(p: &mut u8) {
    d5(p)
}

fn d5(p: &mut u8) {
    d6(p)
}

fn d6(p: &mut u8) {
    set::<B>(p)
}

// `set::<A>` is nearer through the clause, `set::<B>` is 7 calls away.
#[kani::proof_for_contract(set)]
#[kani::stub_verified(in_clause)]
fn clause_nearer_than_check() {
    let _ = in_clause(3);
    let mut p = kani::any();
    d1(&mut p);
}

// `set::<A>` is nearer through the stubbed-out body.
#[kani::proof_for_contract(set)]
#[kani::stub_verified(in_body)]
fn body_nearer_than_check() {
    let _ = in_body(3);
    let mut p = kani::any();
    d1(&mut p);
}
