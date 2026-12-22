// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zloop-contracts

//! A `break` that a macro hides in a `loop_modifies` target, unlabeled or to a label. It would
//! leave the clause evaluation before its end. Kani type-checks the targets as the body of an
//! `FnMut` closure, which a `break` cannot leave. Here the code after the outer loop starts with
//! the bracket of another loop contract, which used to hide the exit from the MIR check.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

macro_rules! brk {
    () => {
        break
    };
    ($label:lifetime) => {
        break $label
    };
}

fn unlabeled(c: bool) {
    let mut x: u32 = 0;
    loop {
        let mut i: u32 = 0;
        #[kani::loop_invariant(i <= 2)]
        #[kani::loop_modifies(&i, { if c { brk!() } &x })]
        while i < 2 {
            i += 1;
        }
        x += 1;
        break;
    }
    let mut j: u32 = 0;
    #[kani::loop_invariant(j <= 2 && on_entry(x) == x)]
    while j < 2 {
        j += 1;
    }
}

fn labeled(c: bool) {
    let mut x: u32 = 0;
    'outer: loop {
        let mut i: u32 = 0;
        #[kani::loop_invariant(i <= 2)]
        #[kani::loop_modifies(&i, { if c { brk!('outer) } &x })]
        while i < 2 {
            i += 1;
        }
        x += 1;
        break;
    }
    let mut j: u32 = 0;
    #[kani::loop_invariant(j <= 2 && on_entry(x) == x)]
    while j < 2 {
        j += 1;
    }
}

#[kani::proof]
fn check() {
    unlabeled(kani::any());
    labeled(kani::any());
}
