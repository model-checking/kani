// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z valid-value-checks
// kani-verify-fail
//! A pointer or a reference rebuilt by `transmute` from the integers of another one: the integers
//! have no provenance, so each harness is UB.
//! FIXME: Kani verifies all of them: <https://github.com/model-checking/kani/issues/5300>.

#[kani::proof]
fn read_through_int_round_trip() {
    let x = 7u32;
    let p: *const u32 = &x;
    let n: usize = unsafe { std::mem::transmute(p) };
    let q: *const u32 = unsafe { std::mem::transmute(std::hint::black_box(n)) };
    let _v = unsafe { q.read() }; // UB: `q` has no provenance
}

#[kani::proof]
fn str_ref_from_integers() {
    let s: &str = "kani";
    let parts: [usize; 2] = unsafe { std::mem::transmute(s) };
    let copy = [std::hint::black_box(parts[0]), parts[1]];
    let _r: &str = unsafe { std::mem::transmute(copy) }; // UB: dangling reference
}
