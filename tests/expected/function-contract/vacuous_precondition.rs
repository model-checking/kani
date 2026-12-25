// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! The check of a contract assumes the precondition before it runs the body. A
//! `proof_for_contract` harness whose inputs all violate the precondition reaches the check, but
//! no execution gets past the assumption, so the harness checks nothing. It now fails as vacuous.
//! Kani used to verify `pre_violated`, `assumed_away`, `with_cover` and `contradiction`,
//! although the postconditions of `f` and `h` are false.

#[kani::requires(x > 0)]
#[kani::ensures(|_| false)]
fn f(x: u8) -> u8 {
    x
}

#[kani::proof_for_contract(f)]
fn pre_violated() {
    f(0);
}

#[kani::proof_for_contract(f)]
fn assumed_away() {
    let x: u8 = kani::any();
    kani::assume(x == 0);
    f(x);
}

/// The cover counts only include the user cover, not the internal cover of the precondition.
#[kani::proof_for_contract(f)]
fn with_cover() {
    let x: u8 = kani::any();
    kani::assume(x == 0);
    kani::cover!(x == 0, "the harness reaches the call");
    f(x);
}

#[kani::proof_for_contract(f)]
fn universal() {
    f(kani::any());
}

// No input satisfies both preconditions. The attributes are in the other order, and `h` has a
// `modifies` clause.
#[kani::ensures(|_| false)]
#[kani::modifies(p)]
#[kani::requires(*p > 5)]
#[kani::requires(*p < 3)]
fn h(p: &mut u8) {
    *p = 0;
}

#[kani::proof_for_contract(h)]
fn contradiction() {
    let mut p = kani::any();
    h(&mut p);
}

#[kani::requires(x > 0)]
#[kani::ensures(|&r| r > 0)]
fn g(x: u8) -> u8 {
    x
}

/// Some inputs violate the precondition, which is fine.
#[kani::proof_for_contract(g)]
fn some_inputs() {
    g(kani::any());
}
