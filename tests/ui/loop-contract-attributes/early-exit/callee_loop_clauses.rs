// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z loop-contracts

//! Call-site `#[kani::loop_invariant]` and `#[kani::loop_modifies]` reject
//! early exits (`return`, `?`, `break`, `continue`), matching ordinary loop
//! contracts.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

fn helper(x: u64) -> Option<u64> {
    if x == 0 { None } else { Some(x) }
}

fn plain_invariant_try(n: u64) -> Option<u64> {
    let mut acc: u64 = 0;
    #[kani::loop_invariant(acc <= helper(n)?)]
    (0..n).for_each(|_| {
        if acc < n {
            acc += 1;
        }
    });
    Some(acc)
}

fn closure_invariant_try(n: u64) -> Option<u64> {
    #[kani::loop_invariant(|acc: &u64| *acc <= helper(n)?)]
    let acc: u64 = (0..n).fold(0u64, |acc, _| acc + 1);
    Some(acc)
}

fn modifies_break(n: u64) -> u64 {
    let mut acc: u64 = 0;
    loop {
        #[kani::loop_modifies({
            if n == 0 {
                break;
            }
            &acc
        })]
        #[kani::loop_invariant(acc <= n)]
        (0..n).for_each(|_| {
            if acc < n {
                acc += 1;
            }
        });
        break;
    }
    acc
}

#[kani::proof]
fn harness() {
    let _ = plain_invariant_try(1);
    let _ = closure_invariant_try(1);
    let _ = modifies_break(1);
}
