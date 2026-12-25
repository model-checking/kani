// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zquantifiers

//! A quantifier predicate in a clause that writes a static. Codegen inlines the predicate into
//! the quantified expression, where Kani cannot check its effects, so it rejects the write at
//! compile time. Kani used to report `VERIFICATION:- SUCCESSFUL`.

static mut COUNT: u8 = 0;

fn bump(_i: usize) -> bool {
    unsafe { COUNT = COUNT.wrapping_add(1) };
    true
}

#[kani::requires(kani::forall!(|i in (0, 2)| bump(i)))]
fn f(x: u8) -> u8 {
    x
}

#[kani::proof_for_contract(f)]
fn check() {
    let _ = f(kani::any());
}
