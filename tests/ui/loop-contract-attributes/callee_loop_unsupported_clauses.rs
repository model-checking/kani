// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z loop-contracts

//! Unsupported macro combinations on call-site loop contracts emit clear diagnostics:
//! - `#[kani::loop_decreases]` on a call-site `let` binding.
//! - `on_entry(...)` referencing a call-site invariant closure parameter.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

fn loopy(n: u64) -> u64 {
    let mut i = 0;
    while i < n {
        i += 1;
    }
    i
}

#[kani::proof]
fn decreases_on_callee_let() {
    let n: u64 = kani::any();
    #[kani::loop_decreases(n)]
    #[kani::loop_invariant(|acc: &u64| *acc <= n)]
    let y = loopy(n);
    assert!(y <= n);
}

#[kani::proof]
fn on_entry_with_closure_param() {
    let n: u64 = kani::any();
    #[kani::loop_invariant(|acc: &u64| *acc >= kani::loop_contract::on_entry(*acc))]
    let y = loopy(n);
    assert!(y <= n);
}
