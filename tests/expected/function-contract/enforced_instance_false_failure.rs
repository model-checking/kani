// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! A known false failure. Kani picks the instance of the function under verification whose
//! frame it enforces on the call graph of the harness, which counts code that does not run, for
//! example a branch that the assumptions of the harness rule out. Here both instances are one
//! call away, so Kani warns and enforces `f::<A>`, the first by name. The harness only checks
//! `f::<B>`, which respects its frame, but that check fails because its frame is not enforced.
//! Main verifies this harness. This test records the current behavior.

trait Pick {
    const ID: u8;
}

struct A;
struct B;

impl Pick for A {
    const ID: u8 = 1;
}

impl Pick for B {
    const ID: u8 = 2;
}

#[kani::modifies(p)]
#[kani::ensures(|_| *p == T::ID)]
fn f<T: Pick>(p: &mut u8) {
    *p = T::ID;
}

#[kani::proof_for_contract(f)]
fn dead_branch_tie() {
    let mut p = kani::any();
    let mode: u8 = kani::any();
    kani::assume(mode == 0);
    if mode == 1 {
        f::<A>(&mut p);
    }
    f::<B>(&mut p);
}
