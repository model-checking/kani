// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! The reproducer of https://github.com/model-checking/kani/issues/5428.

use std::ops::Deref;
struct A;
impl Deref for A {
    type Target = B<Fn(&())>;
    fn deref(&self) -> &Self::Target {
        todo!()
    }
}
struct B<T: ?Sized>(T);
impl<T> B<Fn(T)> {
    fn method(&self) {}
}
fn main() {
    A.method()
}
