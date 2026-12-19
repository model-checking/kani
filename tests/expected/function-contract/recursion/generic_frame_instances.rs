// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! Kani checks the `modifies` clause (the frame) of the instance of a generic function whose
//! contract the harness checks, and a call from that instance to another instance is checked
//! against its frame. Kani used to check the frame of one instance picked among all the
//! reachable ones, so `outer1` checked the frame of `f::<2>` while it checked the contract of
//! `f::<1>`, and the write to `*p` was not reported.

#[kani::requires(n <= 1)]
#[kani::ensures(|_| true)]
fn f<const I: u8>(p: &mut u8, n: u8) {
    if n == 0 {
        *p = 7;
    } else if I == 1 {
        f::<2>(p, 0);
    } else {
        f::<1>(p, 0);
    }
}

#[kani::proof_for_contract(f)]
fn outer1() {
    let mut p = kani::any();
    f::<1>(&mut p, kani::any());
}

#[kani::proof_for_contract(f)]
fn outer2() {
    let mut p = kani::any();
    f::<2>(&mut p, kani::any());
}

/// `g` may write `*p`: the writes of the nested instance are in the frame.
#[kani::requires(n <= 1)]
#[kani::modifies(p)]
#[kani::ensures(|_| true)]
fn g<const I: u8>(p: &mut u8, n: u8) {
    if n == 0 {
        *p = 7;
    } else if I == 1 {
        g::<2>(p, 0);
    } else {
        g::<1>(p, 0);
    }
}

#[kani::proof_for_contract(g)]
fn outer_g() {
    let mut p = kani::any();
    g::<1>(&mut p, kani::any());
}
