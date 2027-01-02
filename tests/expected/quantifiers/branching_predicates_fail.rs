// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z quantifiers -Z loop-contracts

//! Regression tests for https://github.com/model-checking/kani/issues/5004:
//! false branching quantifier predicates (`&&`, `||`, `if`, `match`, `!exists`)
//! and false quantified loop invariants must fail verification, and assuming a
//! satisfiable branching `forall!` must not make subsequent checks unreachable.

#![feature(proc_macro_hygiene)]
#![feature(stmt_expr_attributes)]

#[kani::proof]
fn assert_implication_or_fail() {
    let a: [bool; 2] = kani::any();
    kani::assume(a[0]);
    assert!(kani::forall!(|j: usize in (0, 2)| !a[j] || j > 100), "false !a[j] || j > 100");
}

#[kani::proof]
fn assert_implication_if_fail() {
    let a: [bool; 2] = kani::any();
    kani::assume(a[0]);
    assert!(
        kani::forall!(|j: usize in (0, 2)| if a[j] { j > 100 } else { true }),
        "false if/else implication"
    );
}

#[kani::proof]
fn assert_implication_match_fail() {
    let a: [bool; 2] = kani::any();
    kani::assume(a[0]);
    assert!(
        kani::forall!(|j: usize in (0, 2)| match a[j] {
            true => j > 100,
            false => true,
        }),
        "false match implication"
    );
}

#[kani::proof]
fn assert_not_exists_and_fail() {
    let a: [bool; 2] = kani::any();
    kani::assume(a[0]);
    assert!(!kani::exists!(|j: usize in (0, 2)| a[j] && j <= 100), "false !exists");
}

#[kani::proof]
fn exists_and_false_fail() {
    assert!(kani::exists!(|i in (0, 4)| i > 2 && i > 3), "false exists &&");
}

#[kani::proof]
fn match_multi_arm_fail() {
    assert!(
        kani::forall!(|i in (0, 4)| match i {
            0 => true,
            1 => true,
            2 => false,
            _ => true,
        }),
        "false multi-arm match"
    );
}

#[kani::proof]
fn assume_forall_or_not_vacuous() {
    kani::assume(kani::forall!(|i in (0, 4)| i < 10 || i > 100));
    kani::cover!(true, "reachable after satisfiable assume");
    assert!(false, "must fail after satisfiable assume");
}

#[kani::proof]
fn loop_invariant_implication_fail() {
    let mut a = [false; 2];
    #[kani::loop_invariant(kani::forall!(|j: usize in (0, 2)| !a[j] || j > 100))]
    for i in 0..2usize {
        a[i] = true;
    }
}

#[kani::proof]
#[kani::solver(z3)]
fn exists_checked_add_fail() {
    let a: [u8; 4] = [0, 1, 2, 3];
    assert!(kani::exists!(|i in (0, 8)| i < 4 && a[i] + 1 == 100), "false exists with checked add");
}

#[kani::proof]
#[kani::solver(z3)]
fn exists_guarded_division_fail() {
    assert!(
        kani::exists!(|i in (0, 4)| i != 0 && 10 / i > 100),
        "false exists with guarded division"
    );
}

#[kani::proof]
#[kani::solver(z3)]
fn exists_guarded_remainder_fail() {
    assert!(
        kani::exists!(|i in (1, 4)| if i > 1 { 12 % i == 1 } else { false }),
        "false exists with guarded remainder"
    );
}

#[kani::proof]
#[kani::solver(z3)]
fn exists_branch_free_division_fail() {
    assert!(kani::exists!(|i in (1, 4)| 10 / i > 100), "false branch-free exists with division");
}

#[kani::proof]
fn forall_reassigned_parameter_fail() {
    assert!(
        kani::internal::kani_forall(0usize, 8usize, |mut i: usize| {
            i >>= 1;
            i < 2
        }),
        "false forall with reassigned parameter"
    );
}

fn gt10(x: usize) -> bool {
    x > 10
}

#[kani::proof]
#[kani::solver(z3)]
fn exists_function_call_fail() {
    assert!(kani::exists!(|i in (0, 4)| gt10(i)), "false exists with function call");
}

#[kani::proof]
#[kani::solver(z3)]
fn exists_branching_function_call_fail() {
    assert!(
        kani::exists!(|i in (0, 4)| i < 4 && gt10(i)),
        "false branching exists with function call"
    );
}

#[kani::proof]
fn exists_offset_index_fail() {
    let a: [i64; 3] = [1, 2, 3];
    assert!(kani::exists!(|i in (0, 2)| a[i as usize + 1] > 100), "false exists with offset index");
}

#[kani::proof]
fn exists_function_call_default_solver_fail() {
    assert!(kani::exists!(|i in (0, 4)| gt10(i)), "false exists fallback with default solver");
}
