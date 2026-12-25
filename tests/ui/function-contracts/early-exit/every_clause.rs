// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! Every kind of function contract clause rejects an expression that leaves it. A `return` in
//! the closure of a postcondition returns from the closure, and a jump inside the clause or a
//! `?` inside a closure of the clause stays in it: those are accepted.

fn helper(x: u32) -> Option<u32> {
    if x == 0 { None } else { Some(x) }
}

#[kani::ensures(|r: &u32| old(helper(x)?) == *r)]
fn in_old(x: u32) -> u32 {
    x
}

#[kani::modifies({ if p.is_null() { return; } p })]
unsafe fn in_modifies(p: *mut u8) {}

#[kani::panics_if({ loop { break helper(x)?; } } == 0)]
fn in_panics_if(x: u32) -> u32 {
    x
}

#[kani::panics_only_if({ continue; x == 0 })]
fn in_panics_only_if(x: u32) -> u32 {
    x
}

#[kani::ensures(|r: &u32| helper(*r)? > 0)]
fn in_ensures(x: u32) -> u32 {
    x
}

#[kani::requires('outer: loop { if x > 0 { break 'outer true; } break false; })]
#[kani::requires((0..x).all(|i| { let v = helper(i).map(|v| v + 1); v.is_some() || i == 0 }))]
#[kani::ensures(|r: &u32| { if *r == 0 { return false; } true })]
fn accepted(x: u32) -> u32 {
    x
}

#[kani::proof]
fn harness() {
    let _ = accepted(1);
}
