// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! Check that a call replaced by its contract checks that its reference arguments are not
//! dangling, even though the replacement does not dereference them.
//!
//! Safe code can build a dangling reference through rust-lang/rust#25860, a soundness hole in
//! the type checker that is still open. Passing it to `first` is undefined behavior, which Kani
//! reports when it runs the body of `first`. The contract of `first` holds, so before the
//! replacement checked its arguments, `uses_verified_stub` verified.

static UNIT: &&() = &&();

fn foo<'a, 'b, T>(_: &'a &'b (), v: &'b T, _: &()) -> &'a T {
    v
}

/// Extend the lifetime of `x` to `'static` (rust-lang/rust#25860).
fn extend<'a, T>(x: &'a T) -> &'static T {
    let f: fn(_, &'a T, &()) -> &'static T = foo;
    f(UNIT, x, &())
}

fn dangling() -> &'static [u8; 4] {
    let local = [1u8, 2, 3, 4];
    extend(&local)
}

#[kani::ensures(|_| true)]
fn first(s: &[u8; 4]) -> u8 {
    s[0]
}

#[kani::proof_for_contract(first)]
fn check_first() {
    let a: [u8; 4] = kani::any();
    first(&a);
}

#[kani::proof]
fn uses_body() {
    first(dangling());
}

#[kani::proof]
#[kani::stub_verified(first)]
fn uses_verified_stub() {
    first(dangling());
}
