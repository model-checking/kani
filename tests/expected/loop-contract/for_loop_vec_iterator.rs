// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Check the iterator that a `for` loop with a loop contract uses for a `Vec`: `kani_into_iter`
//! takes the `Vec` by value, and the iterator must keep its elements alive. It used to point into
//! the buffer of the `Vec`, which `kani_into_iter` dropped, so every element read went through a
//! dangling pointer; the loop's `assumption()` hid it in `for` loops.

#[kani::proof]
fn vec_iterator_keeps_elements() {
    let v: Vec<u32> = vec![1, 2, 3];
    let iter = kani::KaniIntoIter::kani_into_iter(v);
    assert_eq!(kani::KaniIter::len(&iter), 3);
    assert_eq!(kani::KaniIter::first(&iter), 1);
    assert_eq!(kani::KaniIter::nth(&iter, 2), 3);
}

#[kani::proof]
fn vec_iterator_keeps_boxed_elements() {
    let v: Vec<Box<u32>> = vec![Box::new(1), Box::new(2)];
    let iter = kani::KaniIntoIter::kani_into_iter(v);
    assert_eq!(*kani::KaniIter::first(&iter), 1);
    assert_eq!(*kani::KaniIter::nth(&iter, 1), 2);
}
