// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! A re-entry of the function under contract verification while Kani evaluates a contract
//! clause goes through the same recursion detection as a re-entry from the body. Here `f`
//! re-enters itself through a function pointer that the harness creates, while Kani evaluates
//! the postcondition of `predicate`. Kani cannot detect this recursion at compile time, so the
//! re-entry fails as unsupported. Kani used to run the original body of `f` for it, outside of
//! the recursion detection, and reported the harness as successful.

#[kani::ensures(|_| cb(0) == 1)]
fn predicate(cb: fn(u8) -> u8) {}

#[kani::requires(x > 0)]
#[kani::ensures(|&r| r == 1)]
fn f(x: u8, cb: fn(u8) -> u8) -> u8 {
    if x > 0 {
        predicate(cb);
    }
    1
}

fn visit(x: u8) -> u8 {
    f(x, visit)
}

#[kani::proof_for_contract(f)]
fn check_f() {
    f(kani::any(), visit);
}
