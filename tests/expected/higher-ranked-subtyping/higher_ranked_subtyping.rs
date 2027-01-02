// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! MIR lets a value be used where a supertype of its type is expected, without a cast. Kani gives
//! a type such as `Box<for<'b> fn(&'b ()) -> u8>` and its supertype `Box<fn(&'static ()) -> u8>`
//! different goto types, and used to crash when a call result, a call argument or an aggregate
//! field had the subtype:
//! - https://github.com/model-checking/kani/issues/5427 ("assign statement with unequal types")
//! - https://github.com/model-checking/kani/issues/5428 ("Function call does not type check")

use std::ops::Deref;

fn one(_: &()) -> u8 {
    1
}

const X: for<'b> fn(&'b ()) -> u8 = one;

fn call_boxed(f: Box<fn(&'static ()) -> u8>) -> u8 {
    f(&())
}

fn make_boxed() -> Box<fn(&'static ()) -> u8> {
    Box::new(X)
}

/// The result of `Box::new` is a `Box<for<'b> fn(&'b ()) -> u8>`, which MIR assigns to a
/// `Box<fn(&'static ()) -> u8>`, as in #5427. Also pass and return such a value.
#[kani::proof]
fn check_call_result() {
    let b = Box::new(X) as Box<fn(&'static ()) -> u8>;
    assert_eq!(b(&()), 1);
    assert_eq!(call_boxed(Box::new(X)), 1);
    assert_eq!(make_boxed()(&()), 1);
    let _send = Box::new(X) as Box<fn(&'static ()) -> u8> as Box<dyn Send>;
}

trait Hr {
    fn get(&self) -> Box<for<'b> fn(&'b ()) -> u8>;
}

impl Hr for u8 {
    fn get(&self) -> Box<for<'b> fn(&'b ()) -> u8> {
        Box::new(X)
    }
}

fn make_hr() -> Box<for<'b> fn(&'b ()) -> u8> {
    Box::new(X)
}

/// The same through a trait object and through a function pointer.
#[kani::proof]
fn check_indirect_call_result() {
    let d: &dyn Hr = &0u8;
    let b: Box<fn(&'static ()) -> u8> = d.get();
    assert_eq!(b(&()), 1);
    let fp: fn() -> Box<for<'b> fn(&'b ()) -> u8> = make_hr;
    let b2: Box<fn(&'static ()) -> u8> = fp();
    assert_eq!(b2(&()), 1);
}

struct W {
    f: Box<fn(&'static ()) -> u8>,
}

/// Fields of structs, tuples, arrays and enum variants.
#[kani::proof]
fn check_aggregate_fields() {
    let hr: Box<for<'b> fn(&'b ()) -> u8> = Box::new(X);
    let w = W { f: hr };
    assert_eq!((w.f)(&()), 1);
    let hr: Box<for<'b> fn(&'b ()) -> u8> = Box::new(X);
    let t: (Box<fn(&'static ()) -> u8>, u8) = (hr, 2);
    assert_eq!((t.0)(&()), 1);
    let hr: Box<for<'b> fn(&'b ()) -> u8> = Box::new(X);
    let a: [Box<fn(&'static ()) -> u8>; 1] = [hr];
    assert_eq!((a[0])(&()), 1);
    let hr: Box<for<'b> fn(&'b ()) -> u8> = Box::new(X);
    let o: Option<Box<fn(&'static ()) -> u8>> = Some(hr);
    assert_eq!((o.unwrap())(&()), 1);
}

struct A;
struct B<T: ?Sized>(T);

fn seven(_: &()) -> u8 {
    7
}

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

/// `method` takes a `&B<dyn Fn(&'x ()) -> u8>`, and is passed the
/// `&B<dyn for<'a> Fn(&'a ()) -> u8>` that `deref` returns, as in #5428.
#[kani::proof]
fn check_call_argument() {
    assert_eq!(A.method(&()), 7);
}

/// The function behind the trait object returns 7, so this assertion must fail.
#[kani::proof]
fn check_call_argument_wrong() {
    assert_eq!(A.method(&()), 8);
}
