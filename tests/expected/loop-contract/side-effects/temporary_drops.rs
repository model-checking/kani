// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! The values and temporaries that a loop contract expression creates are dropped in its
//! evaluation, so their destructors are checked. Here the destructor of `Noisy` writes a global.
//! The `let` statements of the loop contract macros used to keep them alive after the evaluation:
//! the binding of `loop_decreases` and the temporary that it borrows were dropped after the loop,
//! and `on_entry(&n)` saved `&n.clone()`, whose clone was dropped at the end of the block. Kani
//! reported `VERIFICATION:- SUCCESSFUL` for `decreases_value` and `decreases_temporary`, and a
//! failure for `on_entry_reference`, whose assertion holds when the program runs. These run
//! without `-Z loop-contracts`, where Kani still evaluates the expressions.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

static mut COUNT: u32 = 0;

#[derive(Clone, PartialEq, PartialOrd)]
struct Noisy(u32);

impl Drop for Noisy {
    fn drop(&mut self) {
        unsafe { COUNT = COUNT.wrapping_add(1) };
    }
}

#[kani::proof]
fn decreases_value() {
    let mut i: u32 = 0;
    #[kani::loop_invariant(i <= 2)]
    #[kani::loop_decreases(Noisy(2 - i))]
    while i < 2 {
        i += 1;
    }
    // `COUNT` is 0 when the program runs.
    assert!(unsafe { COUNT } == 1);
}

#[kani::proof]
fn decreases_temporary() {
    let mut i: u32 = 0;
    #[kani::loop_invariant(i <= 2)]
    #[kani::loop_decreases(&Noisy(2 - i))]
    while i < 2 {
        i += 1;
    }
    assert!(unsafe { COUNT } == 1);
}

fn on_entry_loop() {
    let n = Noisy(0);
    let mut i: u32 = 0;
    {
        #[kani::loop_invariant(i <= 2 && on_entry(&n).0 == 0)]
        while i < 2 {
            i += 1;
        }
    }
    // `n` is dropped here.
}

#[kani::proof]
fn on_entry_reference() {
    on_entry_loop();
    assert!(unsafe { COUNT } == 1);
}
