// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z quantifiers

#[inline(never)]
fn stop(i: usize) -> ! {
    if i == 0 {
        panic!("stop");
    }
    stop(i - 1)
}

#[inline(never)]
fn checked(i: usize) -> bool {
    if i > 1 {
        stop(i);
    }
    true
}

#[kani::proof]
fn diverging_recursion() {
    assert!(kani::forall!(|i in (0, 2)| checked(i) & checked(i + 1)));
}
