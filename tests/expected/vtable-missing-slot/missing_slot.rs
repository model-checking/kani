// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! A virtual call through a vtable slot that rustc did not lay out is reported as unsupported, instead
//! of crashing the compiler. Miri reports undefined behavior ("`dyn` call trying to call something
//! that is not a method").

// `Sub` has a where-clause that holds for `S` but not for `dyn Sub` itself, so rustc lays out the
// vtable of `dyn Sub` without the slots of `A`'s methods (rust-lang/rust#164521): the call of `get`
// reads a slot that holds the alignment of `S`, not a function.
trait Holds {}
impl<'a> Holds for &'a S {}

trait A {
    fn skip(&self) {}
    fn also_skip(&self) {}
    fn get(&self) -> u32;
}
trait Sub: A
where
    for<'a> &'a Self: Holds,
{
}

struct S;
impl A for S {
    fn get(&self) -> u32 {
        42
    }
}
impl Sub for S {}

#[inline(never)]
fn call(x: &dyn Sub) -> u32 {
    x.get()
}

#[kani::proof]
fn check() {
    std::hint::black_box(call(&S));
}
