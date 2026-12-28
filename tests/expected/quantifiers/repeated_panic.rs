// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z quantifiers

#[inline(never)]
fn stop() -> ! {
    panic!("bad input")
}

#[inline(never)]
fn checked(i: usize) -> bool {
    if i == 1 {
        stop()
    }
    true
}

// Skipping a non-returning call during inlining must preserve its panic check.
#[kani::proof]
fn repeated_calls() {
    assert!(kani::forall!(|i in (0, 2)| checked(i) & checked(i + 1)));
}
