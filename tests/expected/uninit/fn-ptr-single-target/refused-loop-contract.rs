// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks -Z loop-contracts

//! A loop contract havocs the locals that its loop writes, after the memory initialization
//! instrumentation, so a call through a function pointer in a body with a loop contract stays
//! unsupported.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

fn increment(value: u8) -> u8 {
    value + 1
}

#[kani::proof]
fn loop_contract_body() {
    let step: fn(u8) -> u8 = increment;
    let mut counter: u8 = 0;
    #[kani::loop_invariant(counter <= 3)]
    while counter < 3 {
        counter = step(counter);
    }
    assert!(counter == 3);
}
