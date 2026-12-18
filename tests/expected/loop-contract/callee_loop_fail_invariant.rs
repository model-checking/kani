// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z loop-contracts

//! Negative test: a false call-site `#[kani::loop_invariant]` must fail verification.

#![feature(proc_macro_hygiene)]

use std::ops::Range;

#[kani::proof]
fn fold_bad_invariant() {
    let n: u64 = kani::any();
    #[kani::loop_invariant(|acc: &u64, r: &Range<u64>| r.start <= n && r.end == n && *acc == r.start)]
    let acc: u64 = (0..n).fold(0u64, |acc, _| acc.wrapping_add(2));
    assert!(acc == n);
}
