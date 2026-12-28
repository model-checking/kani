// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z quantifiers

#[inline(never)]
fn count(i: usize) -> usize {
    assert!(i == 0, "invalid count");
    i
}

#[kani::proof]
fn zst_count_is_evaluated() {
    let p = [(); 3].as_ptr();
    assert!(kani::forall!(|i in (0, 2)| unsafe { p.add(count(i)) == p }));
}
