// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z unstable-options --prove-safety-only

//! Two harnesses of a codegen unit evaluate the same `on_entry` expression, without
//! `-Z loop-contracts`. The expression needs no check of its effects, so the clause effect check
//! removes its bracket when it handles the first harness, and the second harness then reaches no
//! bracket at all. A panic in the expression must still be a failure of the clause in both
//! harnesses, also with `--prove-safety-only`, which assumes that the program does not panic.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

fn count(a: &[u8; 3], k: usize) -> u8 {
    let mut i = 0;
    #[kani::loop_invariant(i <= 3 && on_entry(a[k]) > 0)]
    while i < 3 {
        i += 1;
    }
    i as u8
}

#[kani::proof]
fn first() {
    let a = [1u8, 2, 3];
    let k: usize = kani::any();
    assert!(count(&a, k) == 3);
}

#[kani::proof]
fn second() {
    let a = [4u8, 5, 6];
    let k: usize = kani::any();
    assert!(count(&a, k) == 3);
}
