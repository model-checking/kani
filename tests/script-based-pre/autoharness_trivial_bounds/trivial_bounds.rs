// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! The reproducer of https://github.com/model-checking/kani/issues/5432, plus a function with
//! a trivially false bound of its own and one without.

#![feature(trivial_bounds)]
#![allow(trivial_bounds)]

#[derive(Debug)]
struct T
where
    str: Sized;

pub fn never_callable(x: u8) -> u8
where
    str: Sized,
{
    x
}

pub fn ok_fn(x: u8) -> u8 {
    x / 2
}
