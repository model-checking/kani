// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! A clause that calls a function with a contract. The callee's own clauses, its body, and its
//! replacement are part of the evaluation of the clause.

/// A function whose precondition writes `*p`.
#[kani::requires({ unsafe { *p = 3 }; true })]
unsafe fn poke(p: *mut u8) -> bool {
    true
}

/// `poke`'s precondition fails: it writes the caller's memory.
#[kani::proof_for_contract(poke)]
fn poke_check() {
    let mut x: u8 = 1;
    let _ = unsafe { poke(&raw mut x) };
}

#[kani::requires(unsafe { poke(p) })]
unsafe fn outer(p: *mut u8) -> u8 {
    unsafe { *p }
}

/// `outer`'s precondition calls `poke`, replaced by its contract, which asserts `poke`'s
/// precondition: that precondition writes the caller's `x`.
#[kani::proof_for_contract(outer)]
#[kani::stub_verified(poke)]
fn nested_clause_check() {
    let mut x: u8 = 1;
    let _ = unsafe { outer(&raw mut x) };
}

/// A function that changes `*p`, which its contract says.
#[kani::modifies(p)]
#[kani::ensures(|r: &bool| *r)]
fn bump(p: &mut u8) -> bool {
    *p = p.wrapping_add(1);
    true
}

#[kani::proof_for_contract(bump)]
fn bump_check() {
    let mut x: u8 = kani::any();
    let _ = bump(&mut x);
}

#[kani::requires({ let mut y = *p; bump(&mut y) && bump(p) })]
fn uses_bump(p: &mut u8) -> u8 {
    *p
}

/// `uses_bump`'s precondition calls `bump`, replaced by its contract, which havocs `*p`: an
/// effect of the clause. Its call on the local `y` is not.
#[kani::proof]
#[kani::stub_verified(bump)]
#[kani::stub_verified(uses_bump)]
fn replaced_callee_modifies() {
    let mut x: u8 = 1;
    let _ = uses_bump(&mut x);
}

#[kani::proof_for_contract(uses_bump)]
#[kani::stub_verified(bump)]
fn replaced_callee_modifies_check() {
    let mut x: u8 = kani::any();
    let _ = uses_bump(&mut x);
}
