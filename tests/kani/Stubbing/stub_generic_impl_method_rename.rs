// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z stubbing
//! Regression tests for issue #5409: stubbing methods defined inside generic `impl<T>` blocks
//! (with or without additional method-level generic or const parameters) must align parent and
//! own generic parameters by declaration index during compatibility checking.

struct Wrapper<T>(T);

impl<T> Wrapper<T> {
    fn map<U>(&self, f: fn(&T) -> U) -> U {
        f(&self.0)
    }

    fn get(&self) -> T
    where
        T: Copy,
    {
        self.0
    }
}

fn stub_map<A, B>(_w: &Wrapper<A>, f: fn(&A) -> B) -> B {
    f(&_w.0)
}

fn stub_get<X>(_w: &Wrapper<X>) -> X
where
    X: Copy,
{
    _w.0
}

struct ArrWrap<T, const N: usize>([T; N]);

impl<T: Copy, const N: usize> ArrWrap<T, N> {
    fn first<U>(&self, _other: U) -> T {
        self.0[0]
    }
}

fn stub_arr<X: Copy, const M: usize, Y>(_w: &ArrWrap<X, M>, _other: Y) -> X {
    _w.0[0]
}

impl Wrapper<i32> {
    fn concrete_get(&self) -> i32 {
        self.0
    }
}

fn stub_concrete(_w: &Wrapper<i32>) -> i32 {
    99
}

#[kani::proof]
#[kani::stub(Wrapper::map, stub_map)]
#[kani::stub(Wrapper::get, stub_get)]
fn check_generic_impl_methods() {
    let w = Wrapper(10u32);
    assert_eq!(w.get(), 10u32);
    assert!(w.map(|x| *x > 5));
}

#[kani::proof]
#[kani::stub(ArrWrap::first, stub_arr)]
fn check_generic_const_impl_method() {
    let a = ArrWrap([7u8, 0, 0, 0]);
    assert_eq!(a.first(true), 7u8);
}

#[kani::proof]
#[kani::stub(Wrapper::concrete_get, stub_concrete)]
fn check_concrete_impl_method() {
    let w = Wrapper(10i32);
    assert_eq!(w.concrete_get(), 99);
}
