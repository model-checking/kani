// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z loop-contracts

//! Check call-site `#[kani::loop_invariant]` (and `#[kani::loop_modifies]`) on
//! callee / iterator-combinator loops (`fold`, `for_each`, `try_for_each`,
//! `from_fn`, `by_ref().for_each(drop)`).

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

use std::ops::{ControlFlow, Range};

#[kani::proof]
fn fold_symbolic_n() {
    let n: u64 = kani::any();
    #[kani::loop_invariant(|acc: &u64, r: &Range<u64>| r.start <= n && r.end == n && *acc == r.start)]
    let acc: u64 = (0..n).fold(0u64, |acc, _| acc + 1);
    assert!(acc == n);
}

#[kani::proof]
fn for_each_symbolic_n() {
    let n: u64 = kani::any();
    let mut acc: u64 = 0;
    #[kani::loop_invariant(acc <= n)]
    (0..n).for_each(|_| {
        if acc < n {
            acc += 1;
        }
    });
    assert!(acc <= n);
}

#[kani::proof]
fn for_each_with_modifies() {
    let n: u64 = kani::any();
    let mut acc: u64 = 0;
    let untouched: u64 = kani::any();
    let orig = untouched;
    #[kani::loop_modifies(&acc)]
    #[kani::loop_invariant(acc <= n)]
    (0..n).for_each(|_| {
        if acc < n {
            acc += 1;
        }
    });
    assert!(acc <= n);
    assert!(untouched == orig);
}

#[kani::proof]
fn try_for_each_control_flow() {
    let n: u64 = kani::any();
    let mut acc: u64 = 0;
    #[kani::loop_modifies(&acc)]
    #[kani::loop_invariant(acc <= n)]
    let res = (0..n).try_for_each(|x| {
        if x == 10 {
            return ControlFlow::Break(acc);
        }
        if acc < n {
            acc += 1;
        }
        ControlFlow::Continue(())
    });
    match res {
        ControlFlow::Break(v) => assert!(v <= n),
        ControlFlow::Continue(()) => assert!(acc <= n),
    }
}

#[kani::proof]
fn try_for_each_result() {
    let n: usize = kani::any();
    let mut acc: usize = 0;
    #[kani::loop_modifies(&acc)]
    #[kani::loop_invariant(acc <= n)]
    let res: Result<(), u8> = (0..n).try_for_each(|x| {
        if x == 42 {
            return Err(1);
        }
        if acc < n {
            acc += 1;
        }
        Ok(())
    });
    match res {
        Ok(()) => assert!(acc <= n),
        Err(e) => {
            assert!(e == 1);
            assert!(acc <= n);
        }
    }
}

#[kani::proof]
fn from_fn_for_each_unbounded() {
    let limit: usize = kani::any();
    let mut i: usize = 0;
    let mut count: usize = 0;
    #[kani::loop_modifies(&i, &count)]
    #[kani::loop_invariant(i <= limit && count <= limit)]
    std::iter::from_fn(|| {
        if i < limit {
            i += 1;
            Some(i)
        } else {
            None
        }
    })
    .for_each(|_| {
        if count < limit {
            count += 1;
        }
    });
    assert!(i <= limit);
    assert!(count <= limit);
}

#[kani::proof]
fn by_ref_for_each_drop() {
    let n: usize = kani::any();
    let mut it = 0..n;
    #[kani::loop_modifies(&it)]
    #[kani::loop_invariant(it.start <= it.end && it.end == n)]
    it.by_ref().for_each(drop);
    assert!(it.start <= n);
}

#[kani::proof]
fn fold_multiple_closure_invariants() {
    let n: u64 = kani::any();
    #[kani::loop_invariant(|acc: &u64, r: &Range<u64>| r.start <= n && r.end == n && *acc == r.start)]
    #[kani::loop_invariant(|acc: &u64| *acc <= n)]
    let acc: u64 = (0..n).fold(0u64, |acc, _| acc + 1);
    assert!(acc == n);
}

#[kani::proof]
fn fold_closure_and_plain_invariants() {
    let n: u64 = kani::any();
    #[kani::loop_invariant(|acc: &u64, r: &Range<u64>| r.start <= n && r.end == n && *acc == r.start)]
    #[kani::loop_invariant(n <= u64::MAX)]
    let acc: u64 = (0..n).fold(0u64, |acc, _| acc + 1);
    assert!(acc == n);
}

fn looping_input() -> u64 {
    let mut s = 0;
    for _ in 0..2 {
        s += 1;
    }
    s
}

fn outer_loop(x: u64) -> u64 {
    let mut s = 0;
    while s < x {
        s += 1;
    }
    s
}

#[kani::proof]
fn outer_call_with_looping_argument() {
    let n: u64 = kani::any();
    kani::assume(n <= u64::MAX - 2);
    #[kani::loop_invariant(|acc: &u64| *acc <= n + 2)]
    let y = outer_loop(looping_input() + n);
    assert!(y == n + 2);
}
