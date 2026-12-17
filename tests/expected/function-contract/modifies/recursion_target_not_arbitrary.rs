// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! Check that Kani reports an error, instead of crashing, when the contract of a recursive
//! function is checked with `#[kani::recursion]` and a `modifies` target's type does not
//! implement `kani::Arbitrary`. The recursive call is replaced by the contract, which havocs
//! the target and so requires `kani::Arbitrary`.

pub struct Countdown {
    pub left: u8,
}

#[kani::recursion]
#[kani::requires(c.left <= 3)]
#[kani::modifies(c)]
#[kani::ensures(|_| c.left == 0)]
fn run_down(c: &mut Countdown) {
    if c.left > 0 {
        c.left -= 1;
        run_down(c);
    }
}

#[kani::proof_for_contract(run_down)]
fn check_run_down() {
    let mut c = Countdown { left: kani::any_where(|n| *n <= 3) };
    run_down(&mut c);
}
