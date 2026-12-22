// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! A recursive function without `#[kani::recursion]`. Kani used to fail this check because
//! the attribute was missing. It now detects the recursion and checks the contract by
//! induction, so the check fails like `../fail_on_two.rs`: the second call of the harness
//! can reach `unreachable!`.

#[kani::ensures(|result : &i32| *result < 3)]
fn fail_on_two(i: i32) -> i32 {
    match i {
        0 => fail_on_two(i + 1),
        1 => 2,
        _ => unreachable!("fail on two"),
    }
}

#[kani::proof_for_contract(fail_on_two)]
fn harness() {
    let first = fail_on_two(0);
    let _ = fail_on_two(first);
}
