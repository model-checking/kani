// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
//
// kani-flags: -Zfunction-contracts -Zstubbing
//
//! This tests that we catch trait mismatches between the stub and the original
//! function, when the stub is reached from a function under contract
//! verification. Kani looks for recursion in the function under verification
//! before it validates the stubs, and must report the mismatch instead of
//! panicking.

fn foo<T>(_x: T) -> bool {
    false
}

trait DoIt {
    fn do_it(&self) -> bool;
}

fn bar<T: DoIt + std::cmp::PartialEq<i32>>(x: T) -> bool {
    x.do_it() && x == 42
}

#[kani::ensures(|r| *r)]
fn check_foo() -> bool {
    foo("hello")
}

#[kani::proof_for_contract(check_foo)]
#[kani::stub(foo, bar)]
fn harness() {
    check_foo();
}
