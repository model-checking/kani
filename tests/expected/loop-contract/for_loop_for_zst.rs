// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z loop-contracts

//! Check that the body of a `for` loop over zero-sized items is verified. Such items need no
//! allocation, so the pointer of the iterator may be dangling.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

#[kani::proof]
fn zst_body_is_reached() {
    let v = vec![(), (), ()];
    #[kani::loop_invariant(true)]
    for _ in v.iter() {
        assert!(false, "reached the loop body");
    }
}

#[kani::proof]
fn zst_count() {
    let v = vec![(), (), ()];
    let mut n: usize = 0;
    #[kani::loop_invariant(n == kani::index)]
    for _ in v.iter() {
        n += 1;
    }
    assert!(n == 3);
}
