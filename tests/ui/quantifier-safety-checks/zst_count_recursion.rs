// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z quantifiers

#[inline(never)]
fn count(i: usize) -> usize {
    if i == 0 { 0 } else { count(i / 2) }
}

#[kani::proof]
fn zst_count_recursion() {
    let p = [(); 3].as_ptr();
    assert!(kani::forall!(|i in (0, 2)| unsafe { p.add(count(i)) == p }));
}
