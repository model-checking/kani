// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z valid-value-checks
// compile-flags: -Zmir-opt-level=2 -Zmir-move-elimination
//! Check a reference to a thread local that is stored in a struct. With move elimination, rustc
//! assigns the reference directly to the field. The valid-value checks then used the type of the
//! static as the type of the field's new value, which crashed the compiler.
#![feature(thread_local)]

use std::cell::Cell;

#[thread_local]
static NUMBER: usize = 7;

#[thread_local]
static CELL: Cell<usize> = Cell::new(1);

struct Wrapper<'a, T>(&'a T);

// The struct must stay in memory for rustc to assign its field.
#[inline(never)]
fn get<'a, T>(wrapper: &Wrapper<'a, T>) -> &'a T {
    wrapper.0
}

#[kani::proof]
fn check_field() {
    let wrapper = Wrapper(&NUMBER);
    assert_eq!(*get(&wrapper), 7);
}

#[kani::proof]
fn check_field_with_interior_mutability() {
    let wrapper = Wrapper(&CELL);
    get(&wrapper).set(2);
    assert_eq!(CELL.get(), 2);
}
