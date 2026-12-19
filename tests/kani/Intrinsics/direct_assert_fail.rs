// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-verify-fail

// Ensure that adding function-pointer semantics does not change direct calls.

#[kani::proof]
fn direct_assert_does_not_regress() {
    kani::assert(false, "direct call must still fail");
}
