// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z loop-contracts

//! The values that `on_entry` and `prev` save do not exist in the program, so their destructors
//! are not part of its behavior: Kani does not run them. Here the destructor writes a global,
//! which keeps its value when the program runs.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

static mut DROPS: u32 = 0;

struct Token(u32);

impl Clone for Token {
    fn clone(&self) -> Self {
        Token(self.0)
    }
}

impl Drop for Token {
    fn drop(&mut self) {
        unsafe { DROPS = DROPS.wrapping_add(1) };
    }
}

fn loop_on_entry(t: &Token) -> u32 {
    let mut i: u32 = 0;
    #[kani::loop_invariant(i <= 2 && on_entry((*t)).0 == t.0)]
    while i < 2 {
        i += 1;
    }
    i
}

fn loop_prev(t: &Token) -> u32 {
    let mut i: u32 = 0;
    #[kani::loop_invariant(i <= 2 && prev((*t)).0 == t.0)]
    while i < 2 {
        i += 1;
    }
    i
}

#[kani::proof]
fn on_entry_drop() {
    let t = Token(1);
    unsafe { DROPS = 0 };
    loop_on_entry(&t);
    assert!(unsafe { DROPS } == 0, "the loop does not drop a Token when the program runs");
    core::mem::forget(t);
}

#[kani::proof]
fn prev_drop() {
    let t = Token(1);
    unsafe { DROPS = 0 };
    loop_prev(&t);
    assert!(unsafe { DROPS } == 0, "the loop does not drop a Token when the program runs");
    core::mem::forget(t);
}
