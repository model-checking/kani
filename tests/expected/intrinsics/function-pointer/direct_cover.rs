// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// Ensure that adding function-pointer semantics does not change direct calls.

#[kani::proof]
fn direct_cover_does_not_regress() {
    kani::cover(true, "direct cover must be satisfied");
}
