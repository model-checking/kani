// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z loop-contracts

//! Soundness regression tests for closures whose environments are mutated through `core::mem::swap`:
//! - `swapped_nested_closures_modifies_a`: an outer `move` closure swaps two nested same-typed
//!   closures and invokes one. Copying the outer closure per call would discard the swap and keep
//!   `a == 0` forever (unsoundly verifying `a == 0`).
//! - `swapped_callee_closures_updates_b`: a callee swaps two same-typed closures capturing `&mut a`
//!   and `&mut b` before calling the first. Propagating pre-swap captures would update `a` instead
//!   of `b` (unsoundly verifying `b == 0`).

#![feature(proc_macro_hygiene)]
#![feature(stmt_expr_attributes)]

fn make_inc(x: &mut u64) -> impl FnMut() + '_ {
    move || *x += 1
}

fn run_outer_swap(n: u64, a: &mut u64, b: &mut u64) {
    let mut f = make_inc(a);
    let mut g = make_inc(b);
    let mut outer = move || {
        core::mem::swap(&mut f, &mut g);
        f();
    };
    let mut i = 0;
    while i < n {
        outer();
        i += 1;
    }
}

fn run_swapped_captures(n: u64, a: &mut u64, b: &mut u64) {
    let mut i = 0;
    while i < n {
        let mut g1 = make_inc(a);
        let mut g2 = make_inc(b);
        core::mem::swap(&mut g1, &mut g2);
        g1();
        i += 1;
    }
}

#[kani::proof]
fn swapped_nested_closures_modifies_a() {
    let mut a: u64 = 0;
    let mut b: u64 = 0;
    #[kani::loop_invariant(a == 0)]
    run_outer_swap(2, &mut a, &mut b);
    assert!(a == 0);
}

#[kani::proof]
fn swapped_callee_closures_updates_b() {
    let mut a: u64 = 0;
    let mut b: u64 = 0;
    #[kani::loop_invariant(b == 0)]
    run_swapped_captures(3, &mut a, &mut b);
    assert!(b == 0);
}
