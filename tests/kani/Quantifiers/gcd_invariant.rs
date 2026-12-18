// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zloop-contracts -Zquantifiers

#![feature(proc_macro_hygiene)]
#![feature(stmt_expr_attributes)]

/// GCD with a quantifier-based loop invariant proving that the set of common
/// divisors is preserved across iterations. Uses a typed `u8` quantifier
/// variable with modulo and short-circuit boolean operators in the predicate
/// body. Inputs are bounded so that the fixed range `(1, 16)` covers every
/// possible divisor of `x` and `y`; the default SAT backend can then unroll the
/// quantifier without relying on an SMT solver's quantifier model completion.
#[kani::requires(x > 0 && y > 0 && x <= 15 && y <= 15)]
#[kani::ensures(|&result| result > 0 && x % result == 0 && y % result == 0)]
fn gcd(x: u8, y: u8) -> u8 {
    let mut a = x;
    let mut b = y;
    let limit = if x >= y { x } else { y };
    #[kani::loop_invariant(
        a > 0
        && a <= limit
        && b <= limit
        // The `d == 0` guard is retained defensively: overflow checks in the
        // predicate body are dropped during pure expression inlining, so if
        // `x % d` were evaluated with `d = 0`, it would be undefined behavior.
        // The range (1, ...) should exclude 0, but the guard provides an extra
        // layer of safety.
        && kani::forall!(|d: u8 in (1, 16)|
            d == 0 || ((x % d == 0 && y % d == 0)
            == (a % d == 0 && b % d == 0)))
    )]
    while b != 0 {
        let t = b;
        b = a % b;
        a = t;
    }
    a
}

#[kani::proof_for_contract(gcd)]
fn check_gcd() {
    let x: u8 = kani::any();
    let y: u8 = kani::any();
    gcd(x, y);
}
