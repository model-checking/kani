// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// Regression test for https://github.com/model-checking/kani/issues/5363.

#[kani::proof]
fn cover_through_function_pointer() {
    let f: fn(bool, &'static str) = kani::cover;
    f(true, "indirect cover must be satisfied");
}
