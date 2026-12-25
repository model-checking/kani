// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! A clause that calls `kani::assume` through a function pointer, in a helper that takes
//! `fn(bool)`. The assumption may not hold, so it fails like a direct call: otherwise it would
//! remove the inputs `x > 5` of the caller of the replacement, whose false assertion would verify.
//! Kani used to report `VERIFICATION:- SUCCESSFUL` for `assume_check` and `assume_replace`.
//! Outside of a clause, the pointer still assumes.

#[inline(never)]
fn call_with(f: fn(bool), c: bool) -> bool {
    f(c);
    true
}

#[kani::requires(call_with(kani::assume, x <= 5))]
fn small(x: u32) -> u32 {
    x
}

#[kani::proof_for_contract(small)]
fn assume_check() {
    small(kani::any());
}

#[kani::proof]
#[kani::stub_verified(small)]
fn assume_replace() {
    let x: u32 = kani::any();
    small(x);
    assert!(x <= 5, "false for x > 5");
}

#[kani::proof]
fn outside_clause() {
    let x: u32 = kani::any();
    call_with(kani::assume, x <= 5);
    assert!(x <= 5);
}
