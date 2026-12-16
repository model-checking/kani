// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! A `return` that a macro expands to in a `modifies` target would return from the replacement of
//! the function before it havocs the target and assumes the postcondition, so the caller would see
//! `x` unchanged. The compiler reports it, also in the code that checks the contract.

macro_rules! target_or_return {
    ($t:expr, $c:expr) => {{
        if $c {
            return;
        }
        $t
    }};
}

#[kani::modifies(target_or_return!(&mut *x, i >= 2))]
#[kani::ensures(|_| *x == 1)]
fn set(x: &mut u8, i: usize) {
    let _ = i;
    *x = 1;
}

#[kani::proof_for_contract(set)]
fn check_set() {
    let mut x = 0u8;
    set(&mut x, kani::any());
}

#[kani::proof]
#[kani::stub_verified(set)]
fn caller() {
    let mut x = 0u8;
    set(&mut x, 5);
    assert!(x == 0);
}
