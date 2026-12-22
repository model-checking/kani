// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! `#[kani::recursion]` is deprecated. Kani warns when it is used, on a function or a method,
//! and the attribute has no effect: `count` is checked by induction because Kani detects that it
//! is recursive, and `wrap`, which is not recursive, still does not need `kani::Arbitrary`.

#[kani::recursion]
#[kani::requires(n <= 10)]
#[kani::ensures(|&r| r == n)]
fn count(n: u32) -> u32 {
    if n == 0 { 0 } else { count(n - 1) + 1 }
}

#[kani::proof_for_contract(count)]
fn check_count() {
    let _ = count(kani::any());
}

pub struct NoArbitrary(u32);

impl NoArbitrary {
    #[kani::recursion]
    #[kani::ensures(|r: &NoArbitrary| r.0 == x)]
    fn wrap(x: u32) -> NoArbitrary {
        NoArbitrary(x)
    }
}

#[kani::proof_for_contract(NoArbitrary::wrap)]
fn check_wrap() {
    let _ = NoArbitrary::wrap(kani::any());
}
