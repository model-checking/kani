// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z loop-contracts

//! Control flow that stays inside a loop clause is allowed: a `?` in a closure within the
//! invariant or within the argument of `on_entry`, and a `break` to a labeled block within the
//! invariant.

#![feature(stmt_expr_attributes, proc_macro_hygiene)]

#[kani::proof]
fn check() {
    let c: Option<u8> = kani::any();
    let mut i: u8 = 0;
    #[kani::loop_invariant(
        i <= 5
            && (|| -> Option<bool> { Some(c? < 255 || true) })().unwrap_or(true)
            && ('ok: {
                if i > 5 {
                    break 'ok false;
                }
                true
            })
            && on_entry((|| -> Option<u8> { Some(c? & 0) })().unwrap_or(0)) == 0
    )]
    while i < 5 {
        i += 1;
    }
    assert!(i == 5);
}
