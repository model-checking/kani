// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! An unsized argument passed by value under `unsized_fn_params` is represented by a fat pointer.
//! Reinterpreting one whose type is a higher-ranked subtype of the parameter type, as for #5427
//! and #5428, used to target the unsized type itself and crash on a size mismatch.

#![feature(unsized_fn_params)]
#![allow(internal_features)]

fn one(_: &()) -> u8 {
    1
}

fn two(_: &()) -> u8 {
    2
}

fn call_unsized(f: dyn Fn(&'static ()) -> u8) -> u8 {
    f(&())
}

fn call_second(fs: [fn(&'static ()) -> u8]) -> u8 {
    fs[1](&())
}

/// `*f` is a `dyn for<'a> Fn(&'a ()) -> u8` passed for a `dyn Fn(&'static ()) -> u8`.
#[kani::proof]
fn check_trait_object_argument() {
    let f: Box<dyn for<'a> Fn(&'a ()) -> u8> = Box::new(one);
    assert_eq!(call_unsized(*f), 1);
}

/// `*fs` is a `[for<'a> fn(&'a ()) -> u8]` passed for a `[fn(&'static ()) -> u8]`.
#[kani::proof]
fn check_slice_argument() {
    let fs: Box<[for<'a> fn(&'a ()) -> u8]> = Box::new([one, two]);
    assert_eq!(call_second(*fs), 2);
}

/// The slice holds `one` and `two`, so this assertion must fail.
#[kani::proof]
fn check_slice_argument_wrong() {
    let fs: Box<[for<'a> fn(&'a ()) -> u8]> = Box::new([one, two]);
    assert_eq!(call_second(*fs), 1);
}
