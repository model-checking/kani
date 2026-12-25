// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! Same as `../gcd_rec_code_fail.rs`, without `#[kani::recursion]`: Kani detects the
//! recursion and checks the contract by induction.

type T = u8;

/// Euclid's algorithm for calculating the GCD of two numbers
#[kani::requires(x != 0 && y != 0)]
#[kani::ensures(|result : &T| *result != 0 && x % *result == 0 && y % *result == 0)]
fn gcd(x: T, y: T) -> T {
    let mut max = x;
    let mut min = y;
    if min > max {
        let val = max;
        max = min;
        min = val;
    }
    let res = max % min;
    if res == 0 { min } else { gcd(min, res + 1) }
}

#[kani::proof_for_contract(gcd)]
fn simple_harness() {
    let _ = gcd(kani::any(), kani::any());
}
