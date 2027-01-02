// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z quantifiers

#[kani::proof]
fn two_reads() {
    let a: [u8; 3] = [1, 2, 3];
    let t = a.as_ptr();
    unsafe {
        assert!(kani::forall!(|i in (0, 2)| *t.add(i) < *t.add(i + 1)));
    }
}

#[kani::proof]
#[kani::should_panic]
fn unsorted() {
    let a: [u8; 3] = [1, 3, 2];
    let t = a.as_ptr();
    unsafe {
        assert!(kani::forall!(|i in (0, 2)| *t.add(i) < *t.add(i + 1)));
    }
}

#[kani::proof]
fn compare_adjacent_elements() {
    let a: [u32; 3] = kani::any();
    let t = a.as_ptr();
    unsafe {
        let all = kani::forall!(|i in (0, 2)| *t.add(i) < *t.add(i + 1));
        let any = kani::exists!(|i in (0, 2)| *t.add(i) < *t.add(i + 1));
        assert_eq!(all, a[0] < a[1] && a[1] < a[2]);
        assert_eq!(any, a[0] < a[1] || a[1] < a[2]);
    }
}

// Inlining either call visits the same non-returning panic function.
#[inline(never)]
fn checked_bound(n: usize) -> usize {
    if n > 2 {
        unreachable!();
    }
    n
}

#[kani::proof]
fn nested_calls() {
    assert!(kani::forall!(|i in (0, 2)| i < checked_bound(checked_bound(2))));
}

fn increasing_array() -> [u8; 3] {
    let a: [u8; 3] = kani::any();
    let t = a.as_ptr();
    unsafe {
        kani::assume(kani::forall!(|i in (0, 2)| *t.add(i) < *t.add(i + 1)));
    }
    a
}

#[kani::proof]
fn assume_increasing() {
    let a = increasing_array();
    assert!(a[0] < a[1] && a[1] < a[2]);
}

#[kani::proof]
#[kani::should_panic]
fn assume_increasing_is_satisfiable() {
    let a = increasing_array();
    assert_ne!(a, [1, 2, 3]);
}
