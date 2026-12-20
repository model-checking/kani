// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zloop-contracts

//! Every loop contract expression rejects an expression that leaves it. Kani evaluates
//! `on_entry` and `prev` expressions, `loop_modifies` targets and `loop_decreases` measures in
//! the enclosing function, where a `return`, a `?`, or a `break` or `continue` of the loop
//! would leave the code that evaluates the clause.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

fn helper(x: u32) -> Option<u32> {
    if x == 0 { None } else { Some(x) }
}

fn in_invariant(n: u32) -> Option<u32> {
    let mut i = 0;
    #[kani::loop_invariant(i <= helper(n)?)]
    while i < n {
        i += 1;
    }
    Some(i)
}

fn in_prev(n: u32) -> u32 {
    let mut i = 0;
    #[kani::loop_invariant(i <= n && prev({ if i > 5 { return 0; } i }) < i)]
    while i < n {
        i += 1;
    }
    i
}

fn in_on_entry(n: u32) -> u32 {
    let mut i = 0;
    'outer: loop {
        #[kani::loop_invariant(i <= n && on_entry({ if n == 0 { continue 'outer; } n }) == n)]
        while i < n {
            i += 1;
        }
        break 'outer;
    }
    i
}

fn in_modifies(n: u32) -> u32 {
    let mut i = 0;
    loop {
        #[kani::loop_invariant(i <= n)]
        #[kani::loop_modifies({ if n == 0 { break; } &i })]
        while i < n {
            i += 1;
        }
        break;
    }
    i
}

fn in_decreases(n: u32) -> Option<u32> {
    let mut i = 0;
    #[kani::loop_invariant(i <= n)]
    #[kani::loop_decreases(n.checked_sub(i)?)]
    while i < n {
        i += 1;
    }
    Some(i)
}

#[kani::proof]
fn harness() {
    let _ = in_invariant(1);
    let _ = in_prev(1);
    let _ = in_on_entry(1);
    let _ = in_modifies(1);
    let _ = in_decreases(1);
}
