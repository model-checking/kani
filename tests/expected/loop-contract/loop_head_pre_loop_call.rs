// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z loop-contracts

//! A variable initialized by a call before a loop with a contract, after a reference made from a
//! raw pointer that splits the block: the call runs once, before the loop, and the loop
//! contract transformation does not run it again at the loop head.

#![feature(proc_macro_hygiene)]
#![feature(stmt_expr_attributes)]

#[inline(never)]
fn bump(c: &mut u8) -> [u8; 2] {
    *c += 1;
    [*c, 0]
}

#[kani::proof]
fn call_runs_once() {
    let x: u8 = 0;
    let good: *const u8 = &raw const x;
    let mut c: u8 = 0;
    let _r: &u8 = unsafe { &*good };
    let n: [u8; 2] = bump(&mut c);
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 2)]
    while i < 2 {
        let _t: &u8 = unsafe { &*good };
        i += 1;
    }
    kani::assert(n[0] == 1 && c == 1, "the call ran once");
}
