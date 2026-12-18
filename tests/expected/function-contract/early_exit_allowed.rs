// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! Control flow that stays inside a clause is allowed: a `return` in the closure of a
//! postcondition, a `?` in a closure within a clause, also within the argument of `old`, and a
//! `break` or `continue` to a loop or a labeled block within a clause.

#[kani::requires((|| -> Option<bool> { Some(c? || true) })().unwrap_or(true))]
#[kani::requires('done: {
    if c.is_none() {
        break 'done true;
    }
    true
})]
#[kani::requires({
    let mut n = 0u8;
    loop {
        n += 1;
        if n < 3 {
            continue;
        }
        break;
    }
    n == 3
})]
#[kani::ensures(|r: &u8| {
    if c.is_none() {
        return *r == 0;
    }
    *r == 1
})]
#[kani::ensures(|r: &u8| *r == u8::from(old((|| -> Option<bool> { Some(c?) })().is_some())))]
fn f(c: Option<bool>) -> u8 {
    if c.is_none() { 0 } else { 1 }
}

#[kani::proof_for_contract(f)]
fn check_f() {
    let _ = f(kani::any());
}
