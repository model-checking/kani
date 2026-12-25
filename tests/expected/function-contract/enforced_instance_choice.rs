// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! Kani enforces the `modifies` clause of one instance of the function under verification per
//! harness. If the call graph of a harness reaches more than one instance, Kani warns, enforces
//! the nearest instance on that graph (ties are broken by name), and a check of another
//! instance fails verification at run time.
//!
//! Kani used to report a compile error for such a harness, which stopped the whole crate. That
//! was also wrong for `clause_around`: the precondition of the verified stub `g` calls `set::<B>`
//! by path, but a call made while Kani evaluates a contract clause does not start a check. So
//! the harness only checks `set::<A>`, and it verifies, as on main. Kani leaves verified stubs
//! out of the call graph that it uses to pick the instance, so it does not even warn there.

trait Pick {
    const ID: u8;
}

struct A;
struct B;

impl Pick for A {
    const ID: u8 = 1;
}

impl Pick for B {
    const ID: u8 = 2;
}

#[kani::modifies(p)]
#[kani::ensures(|_| *p == T::ID)]
fn set<T: Pick>(p: &mut u8) {
    *p = T::ID;
}

fn set_b_ok(x: u8) -> bool {
    let mut p = x;
    set::<B>(&mut p);
    p == 2
}

#[kani::requires(set_b_ok(x))]
#[kani::ensures(|&r| r == x)]
fn g(x: u8) -> u8 {
    x
}

#[kani::proof_for_contract(g)]
fn g_check() {
    g(kani::any());
}

#[kani::proof_for_contract(set)]
#[kani::stub_verified(g)]
fn clause_around() {
    let _ = g(3);
    let mut p = kani::any();
    set::<A>(&mut p);
    let _ = g(4);
}

// `f::<B>` writes `q` outside its frame.
#[kani::modifies(p)]
#[kani::ensures(|_| *p == T::ID)]
fn f<T: Pick>(p: &mut u8, q: &mut u8) {
    *p = T::ID;
    if T::ID == 2 {
        *q = 9;
    }
}

// Each harness checks one instance, and Kani enforces the frame of that one.
#[kani::proof_for_contract(f)]
fn check_a() {
    let (mut p, mut q) = (kani::any(), kani::any());
    f::<A>(&mut p, &mut q);
}

#[kani::proof_for_contract(f)]
fn check_b() {
    let (mut p, mut q) = (kani::any(), kani::any());
    f::<B>(&mut p, &mut q);
}

// Both instances are one call away, so Kani enforces `f::<A>`, the first by name, and the check
// of `f::<B>` fails.
#[kani::proof_for_contract(f)]
fn either() {
    let (mut p, mut q) = (kani::any(), kani::any());
    if kani::any() {
        f::<A>(&mut p, &mut q);
    } else {
        f::<B>(&mut p, &mut q);
    }
}

fn via_helper(p: &mut u8, q: &mut u8) {
    f::<A>(p, q);
}

// `f::<B>` is one call away, and `f::<A>` two, so Kani enforces `f::<B>`, whose write of `q` it
// reports. The check of `f::<A>` fails.
#[kani::proof_for_contract(f)]
fn nearest() {
    let (mut p, mut q) = (kani::any(), kani::any());
    if kani::any() {
        via_helper(&mut p, &mut q);
    } else {
        f::<B>(&mut p, &mut q);
    }
}
