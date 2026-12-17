// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z valid-value-checks
// kani-verify-fail
//! A reference to a type that has no values, made by `transmute`: each harness is UB.
//! FIXME: Kani verifies all of them: <https://github.com/model-checking/kani/issues/5299>.

enum Never {}

#[kani::proof]
fn ref_to_uninhabited() {
    let v = 42i32;
    let r: &i32 = &v;
    let _x: &(i32, Never) = unsafe { std::mem::transmute(r) }; // UB
}

#[kani::proof]
fn ref_to_ref_to_uninhabited() {
    let v = 42i32;
    let r: &i32 = &v;
    let rr: &&i32 = &r;
    let _x: &&(i32, Never) = unsafe { std::mem::transmute(rr) }; // UB: `*_x` is invalid
}
