// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z loop-contracts

//! A `for` loop with a loop contract over `s: &mut [T]` yields `&mut T`, so the loop body writes
//! the slice. It used to yield copies of the elements, so `no_write` verified.
//! See <https://github.com/model-checking/kani/issues/5345>.

#![feature(proc_macro_hygiene)]
#![feature(stmt_expr_attributes)]

#[derive(Clone, Copy)]
struct S {
    v: u8,
}

impl S {
    fn set(&mut self, v: u8) {
        self.v = v;
    }
}

/// False: the loop writes `a[0]`.
#[kani::proof]
fn no_write() {
    let mut a = [S { v: 0 }; 3];
    let s: &mut [S] = &mut a;
    #[kani::loop_invariant(true)]
    for x in s {
        x.set(1);
    }
    assert!(a[0].v == 0, "the loop does not write");
}

#[kani::proof]
fn write_all() {
    let mut a = [0u8; 3];
    let p = &raw const a;
    let s: &mut [u8] = &mut a;
    #[kani::loop_invariant(unsafe {
        (kani::index < 1 || (*p)[0] == 7)
            && (kani::index < 2 || (*p)[1] == 7)
            && (kani::index < 3 || (*p)[2] == 7)
    })]
    for x in s {
        *x = 7;
    }
    assert!(a == [7; 3], "the loop writes every element");
}

/// The elements do not have to be `Copy`.
struct NotCopy(u8);

#[kani::proof]
fn write_not_copy() {
    let mut a = [NotCopy(0), NotCopy(0)];
    let p = &raw const a;
    let s: &mut [NotCopy] = &mut a;
    #[kani::loop_invariant(kani::index == 0 || unsafe { (*p)[0].0 == 1 })]
    for x in s {
        x.0 = 1;
    }
    assert!(a[0].0 == 1, "the loop writes the first element");
}

#[kani::proof]
fn empty() {
    let mut a: [u8; 0] = [];
    let s: &mut [u8] = &mut a;
    #[kani::loop_invariant(true)]
    for x in s {
        *x = 7;
    }
}
