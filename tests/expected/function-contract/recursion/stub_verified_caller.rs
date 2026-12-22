// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! A caller can use the contract of a recursive function, checked by induction without
//! `#[kani::recursion]`, with `stub_verified`.

#[kani::requires(n < 1_000_000)]
#[kani::ensures(|&r| r == n)]
fn count(n: u32) -> u32 {
    if n == 0 { 0 } else { count(n - 1) + 1 }
}

#[kani::proof_for_contract(count)]
fn check_count() {
    let _ = count(kani::any());
}

#[kani::proof]
#[kani::stub_verified(count)]
fn caller() {
    let n: u32 = kani::any();
    kani::assume(n < 1_000_000);
    assert_eq!(count(n), n);
}
