// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// Regression test for https://github.com/model-checking/kani/issues/5351.

#[kani::proof]
fn assert_true_through_function_pointer() {
    let f: fn(bool, &'static str) = kani::assert;
    f(true, "must pass");
}

#[kani::proof]
fn assume_false_through_function_pointer() {
    let f: fn(bool) = kani::assume;
    f(false);
    assert!(false, "unreachable if assume worked");
}

#[kani::proof]
fn assume_true_through_function_pointer() {
    let f: fn(bool) = kani::assume;
    f(true);
    kani::cover!(true, "code after indirect assume(true) is reachable");
}

#[kani::proof]
fn direct_assert_does_not_regress() {
    kani::assert(true, "direct call must still pass");
}

#[kani::proof]
fn direct_assume_does_not_regress() {
    kani::assume(false);
    assert!(false, "unreachable if direct assume worked");
}
