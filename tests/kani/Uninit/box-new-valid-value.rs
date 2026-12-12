// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks -Z valid-value-checks

//! `Box::new` with both checks enabled. The value-validity check inserts `&raw const *ptr` for
//! the box's uninitialized allocation, and the initialization checks used to report that as a read
//! of uninitialized memory.

#[derive(Clone, Copy, PartialEq)]
struct Pair {
    flag: bool,
    value: u32,
}

#[kani::proof]
fn box_new_u32() {
    let b = Box::new(42u32);
    assert!(*b == 42);
}

#[kani::proof]
fn box_new_struct() {
    let b = Box::new(Pair { flag: true, value: 7 });
    assert!(*b == Pair { flag: true, value: 7 });
}
