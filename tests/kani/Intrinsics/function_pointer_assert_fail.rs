// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-verify-fail

// Regression test for https://github.com/model-checking/kani/issues/5351.

#[kani::proof]
fn assert_false_through_function_pointer() {
    let f: fn(bool, &'static str) = kani::assert;
    f(false, "must fail");
}
