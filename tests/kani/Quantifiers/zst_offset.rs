// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z quantifiers

#[kani::proof]
fn zst_two_adds_true() {
    let a = [(); 3];
    let t = a.as_ptr();
    unsafe {
        assert!(kani::forall!(|i in (0, 2)| t.add(i) == t.add(i + 1)));
    }
}

#[kani::proof]
#[kani::should_panic]
fn zst_two_adds_false() {
    let a = [(); 3];
    let t = a.as_ptr();
    unsafe {
        assert!(kani::forall!(|i in (0, 2)| (t.add(i) == t.add(i + 1)) == (i == 0)));
    }
}

#[kani::proof]
fn zst_large_count() {
    let p = [(); 3].as_ptr();
    // Zero-sized offsets need no conversion to isize (issue #3896).
    assert!(kani::forall!(|i in (0, 2)| unsafe { p.add(usize::MAX - i) == p }));
}
