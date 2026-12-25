// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z restrict-vtable

//! A pointer to a trait object can be used where a pointer to a supertype is expected, e.g. a
//! `&dyn for<'a> Fn(&'a ())` where a `&dyn Fn(&'static ())` is expected, with no new vtable. With
//! `-Z restrict-vtable`, the targets of a call through the supertype used to be looked up for the
//! supertype only. The list was empty, and the call failed with a "missing definition"
//! assertion. Check calls through the supertype after each kind of subtype coercion.

#![feature(unsized_fn_params)]
#![allow(internal_features)]

use std::ops::Deref;

fn seven(_: &()) -> u8 {
    7
}

struct A;
struct B<T: ?Sized>(T);

impl Deref for A {
    type Target = B<dyn Fn(&()) -> u8>;
    fn deref(&self) -> &Self::Target {
        &B(seven)
    }
}

impl<T> B<dyn Fn(T) -> u8> {
    fn method(&self, x: T) -> u8 {
        (self.0)(x)
    }
}

/// A call argument, with the trait object nested in `B` (#5428).
#[kani::proof]
fn check_call_argument() {
    assert_eq!(A.method(&()), 7);
}

/// An assignment, where rustc inserts a `Subtype` cast.
#[kani::proof]
fn check_assignment() {
    let f: &dyn for<'a> Fn(&'a ()) -> u8 = &seven;
    let g: &dyn Fn(&'static ()) -> u8 = f;
    assert_eq!(g(&()), 7);
}

struct Holder {
    f: Box<dyn Fn(&'static ()) -> u8>,
}

/// A field of an aggregate, with the trait object in a `Box`.
#[kani::proof]
fn check_aggregate_field() {
    let f: Box<dyn for<'a> Fn(&'a ()) -> u8> = Box::new(seven);
    let holder = Holder { f };
    assert_eq!((holder.f)(&()), 7);
}

fn call_unsized(f: dyn Fn(&'static ()) -> u8) -> u8 {
    f(&())
}

/// An unsized argument passed by value.
#[kani::proof]
fn check_unsized_argument() {
    let f: Box<dyn for<'a> Fn(&'a ()) -> u8> = Box::new(seven);
    assert_eq!(call_unsized(*f), 7);
}

/// The function behind the trait object returns 7, so this assertion must fail.
#[kani::proof]
fn check_call_argument_wrong() {
    assert_eq!(A.method(&()), 8);
}
