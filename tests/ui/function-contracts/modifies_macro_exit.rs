// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! A `return` that a macro expands to in a `modifies` target would return from the code that
//! checks the contract before the body of the function runs, so the out-of-bounds access of the
//! body would not be verified. The compiler reports it.

macro_rules! target_or_return {
    ($t:expr, $c:expr) => {{
        if $c {
            return;
        }
        $t
    }};
}

#[kani::modifies(target_or_return!(&mut *x, i >= 2))]
fn fill(x: &mut u8, i: usize) {
    let a = [0u8; 2];
    *x = a[i];
}

#[kani::proof_for_contract(fill)]
fn check_fill() {
    let mut x = 0u8;
    fill(&mut x, kani::any());
}
