// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z quantifiers

//! Test that a quantified variable without a type annotation has the type `usize`, so that the
//! predicate can access a field or call a method on an element that it indexes.
//! See https://github.com/model-checking/kani/issues/5443

struct Entry {
    value: u8,
}

impl Entry {
    fn get(&self) -> u8 {
        self.value
    }
}

#[kani::proof]
fn check_forall() {
    let a = [Entry { value: 1 }, Entry { value: 2 }];
    assert!(kani::forall!(|i in (0, 2)| a[i].value > 0));
    assert!(!kani::forall!(|i in (0, 2)| a[i].get() > 1));
}

#[kani::proof]
fn check_exists() {
    let a = [Entry { value: 1 }, Entry { value: 2 }];
    assert!(kani::exists!(|i in (0, 2)| a[i].value == 2));
    assert!(!kani::exists!(|i in (0, 2)| a[i].value == 3));
}

/// The predicate is trivial because the default solver is slow on ranges without bounds.
#[kani::proof]
fn check_unbounded() {
    assert!(kani::forall!(|i| i.wrapping_add(0) == i));
    // This only shows that the code compiles: a false `exists!` with a method call can verify too.
    // See https://github.com/model-checking/kani/issues/5439
    assert!(kani::exists!(|i| i.wrapping_add(0) == i));
}
