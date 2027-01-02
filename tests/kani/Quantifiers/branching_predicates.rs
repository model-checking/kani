// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z quantifiers -Z loop-contracts

//! Regression tests for https://github.com/model-checking/kani/issues/5004:
//! branching quantifier predicates (`&&`, `||`, `if`, `match`) must preserve
//! all branches rather than keeping only the last assignment in block order.

#![feature(proc_macro_hygiene)]
#![feature(stmt_expr_attributes)]

#[kani::proof]
fn forall_and_true() {
    assert!(kani::forall!(|i in (0, 4)| i < 10 && i < 20));
}

#[kani::proof]
fn forall_or_commuted_true() {
    let a: [bool; 2] = kani::any();
    kani::assume(a[0] && !a[1]);
    kani::cover!(a[0] && !a[1], "a == [true, false]");
    assert!(kani::forall!(|j: usize in (0, 2)| j < 1 || !a[j]));
}

#[kani::proof]
fn forall_if_else_true() {
    assert!(kani::forall!(|i in (0, 4)| if i < 2 { i <= 1 } else { i >= 2 }));
}

#[kani::proof]
fn forall_match_multi_arm_true() {
    assert!(kani::forall!(|i in (0, 4)| match i {
        0 => true,
        1 | 2 => i > 0,
        _ => i == 3,
    }));
}

#[kani::proof]
fn exists_or_true() {
    assert!(kani::exists!(|i in (0, 4)| i == 3 || i > 100));
}

#[kani::proof]
fn exists_and_true() {
    assert!(kani::exists!(|i in (0, 4)| i >= 2 && i < 3));
}

#[kani::proof]
fn sequential_diamonds_true() {
    assert!(kani::forall!(|i in (0, 4)| (i < 2 && i < 3) == (i == 0 || i == 1)));
}

#[kani::proof]
fn nested_quantifier_with_branches() {
    assert!(kani::forall!(|i in (0, 2)| {
        kani::exists!(|j in (0, 2)| i != j && j < 2)
    }));
}

#[kani::proof]
fn loop_invariant_true_implication() {
    let mut a = [false; 2];
    let mut i = 0usize;
    #[kani::loop_invariant(i <= 2 && kani::forall!(|j: usize in (0, 2)| j >= i || a[j]))]
    while i < 2 {
        a[i] = true;
        i += 1;
    }
    assert!(a[0] && a[1]);
}

#[kani::proof]
fn guarded_index_forall() {
    let a = [0u8; 4];
    assert!(kani::forall!(|i in (0, 8)| i >= 4 || a[i] == 0));
}

#[kani::proof]
fn guarded_division_forall() {
    assert!(kani::forall!(|i in (0, 4)| i == 0 || 10 / i >= 2));
}

#[kani::proof]
fn match_four_arm_join_forall() {
    assert!(kani::forall!(|i: u8 in (0, 4)| {
        let y = match i {
            0 => 1u8,
            1 => 2,
            2 => 3,
            _ => 4,
        };
        y == i + 1
    }));
}

#[kani::proof]
fn assume_forall_consequence() {
    let a: [bool; 4] = kani::any();
    kani::assume(kani::forall!(|i in (0, 4)| a[i] || i > 100));
    assert!(a[2]);
}

#[kani::proof]
fn exists_and_offset_index_true() {
    let a: [i64; 3] = [1, 2, 3];
    let x: i64 = kani::any();
    kani::assume(x == 2);
    assert!(kani::exists!(|i in (0, 2)| a[i as usize] <= x && a[i as usize + 1] > x));
}

#[kani::proof]
fn forall_and_indexed_true() {
    let a: [i64; 3] = [1, 2, 3];
    assert!(kani::forall!(|i in (0, 3)| a[i as usize] > 0 && a[i as usize] < 4));
}
