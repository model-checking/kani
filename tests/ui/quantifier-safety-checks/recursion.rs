// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z quantifiers

#[inline(never)]
fn halve(i: usize) -> bool {
    i == 0 || halve(i / 2)
}

#[kani::proof]
fn direct_recursion() {
    assert!(kani::forall!(|i in (0, 3)| halve(i)));
}
