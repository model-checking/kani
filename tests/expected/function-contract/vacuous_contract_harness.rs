// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! A `proof_for_contract` harness that never reaches the contract check of its target checks
//! nothing, so it fails as vacuous. A call to the target made while Kani evaluates a contract
//! clause runs the original body, so it does not check the contract either. Kani used to
//! report `via_clause` and `unreachable_call` as successful, although the postcondition of
//! `target` is false.

#[kani::ensures(|_| false)]
fn target() -> bool {
    true
}

#[kani::ensures(|_| target())]
fn wrapper() {}

/// The only call to `target` is in the postcondition of `wrapper`.
#[kani::proof_for_contract(target)]
fn via_clause() {
    wrapper();
}

/// No execution calls `target`.
#[kani::proof_for_contract(target)]
fn unreachable_call() {
    let x: u8 = kani::any();
    kani::assume(x > 10);
    if x < 5 {
        target();
    }
}

#[kani::proof_for_contract(target)]
fn direct() {
    target();
}

#[kani::ensures(|&r| r)]
fn valid() -> bool {
    true
}

/// Some executions do not call `valid`, which is fine.
#[kani::proof_for_contract(valid)]
fn some_paths() {
    if kani::any() {
        valid();
    }
}
