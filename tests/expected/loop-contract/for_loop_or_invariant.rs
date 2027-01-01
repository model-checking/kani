// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z loop-contracts

//! Check that `#[kani::loop_invariant]` on a `for` loop parenthesizes the user
//! invariant when conjoining `kani::index <= kani::iter_len`, so `||` and other
//! lower-precedence operators do not evaluate outside the index bound.
//! <https://github.com/model-checking/kani/issues/5463>

#![feature(stmt_expr_attributes, proc_macro_hygiene)]

#[kani::proof]
fn for_loop_or_invariant_pass() {
    let a: [u8; 4] = kani::any();
    let mut last = 0;
    #[kani::loop_invariant(kani::index == 0 || last == a[kani::index - 1])]
    for x in a {
        last = x;
    }
    assert!(last == a[3]);
}

#[kani::proof]
fn for_loop_if_else_invariant_pass() {
    let a: [u8; 4] = kani::any();
    let mut last = 0;
    #[kani::loop_invariant(if kani::index == 0 { true } else { last == a[kani::index - 1] })]
    for x in a {
        last = x;
    }
    assert!(last == a[3]);
}

#[kani::proof]
fn for_loop_multiple_invariants_with_or_pass() {
    let a: [u8; 4] = kani::any();
    let mut last = 0;
    #[kani::loop_invariant(kani::index <= 4)]
    #[kani::loop_invariant(kani::index == 0 || last == a[kani::index - 1])]
    for x in a {
        last = x;
    }
    assert!(last == a[3]);
}

#[kani::proof]
#[kani::should_panic]
fn for_loop_or_invariant_false_fails() {
    let a: [u8; 4] = kani::any();
    let mut last = 0;
    #[kani::loop_invariant(kani::index == 0 || last == 99)]
    for x in a {
        last = x;
    }
    assert!(last == a[3]);
}
