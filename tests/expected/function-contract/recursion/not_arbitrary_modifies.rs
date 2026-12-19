// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! `run_down` is recursive, so Kani checks its contract by induction: it replaces the recursive
//! call with the contract, which havocs the `modifies` target with `kani::any()`. The target's
//! type does not implement `kani::Arbitrary`, so Kani reports an error at the `modifies` clause.

pub struct Countdown {
    pub left: u8,
}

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
