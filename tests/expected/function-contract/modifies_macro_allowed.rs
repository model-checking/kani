// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! A macro in a `modifies` target is allowed when the control flow of its expansion stays inside
//! the target: a `break` to a labeled block of the expansion, and a panic. The target may come
//! before or after the other clauses.

macro_rules! pick {
    ($t:expr, $c:expr, $p:expr) => {
        'pick: {
            if $c {
                break 'pick $t;
            }
            if $p {
                panic!("unreachable");
            }
            $t
        }
    };
}

#[kani::modifies(pick!(&mut *x, i >= 2, i > 100))]
#[kani::ensures(|_| *x == 1)]
fn set(x: &mut u8, i: usize) {
    let _ = i;
    *x = 1;
}

#[kani::ensures(|_| *x == 2)]
#[kani::modifies(pick!(&mut *x, i >= 2, i > 100))]
fn set_two(x: &mut u8, i: usize) {
    let _ = i;
    *x = 2;
}

#[kani::proof_for_contract(set_two)]
fn check_set_two() {
    let mut x = 0u8;
    set_two(&mut x, kani::any_where(|i| *i < 100));
}

#[kani::proof_for_contract(set)]
fn check_set() {
    let mut x = 0u8;
    set(&mut x, kani::any_where(|i| *i < 100));
}

#[kani::proof]
#[kani::stub_verified(set)]
fn caller() {
    let mut x = 0u8;
    set(&mut x, 5);
    assert!(x == 1);
}
