// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! A `proof_for_contract` harness checks the contract of one call to its target. Kani enforces
//! the frame of the instance that the harness reaches first on the static call graph, and
//! rejects a harness that may check two instances. But `f::<A>` returns a function pointer (or
//! a boxed closure) that calls `f::<B>`, and the harness calls it after the check of `f::<A>`
//! ended. That second check of `f::<B>` started outside any check, and Kani did not enforce its
//! frame, so `escape_fn_ptr` and `escape_dyn` verified although `f::<B>` writes `q` outside its
//! frame (as `only_b` shows). A second check now fails verification, also for a second call to
//! the same instance (`twice`), which the contract instrumentation already rejected. Kani then
//! checks the contract of the second call as for the first, as the instrumentation does.

trait Pick {
    const ID: u8;
    fn next() -> Option<fn(&mut u8, &mut u8)>;
    fn next_dyn() -> Option<Box<dyn Fn(&mut u8, &mut u8)>>;
}

struct A;
struct B;

impl Pick for A {
    const ID: u8 = 1;
    fn next() -> Option<fn(&mut u8, &mut u8)> {
        Some(call_b)
    }
    fn next_dyn() -> Option<Box<dyn Fn(&mut u8, &mut u8)>> {
        Some(Box::new(|p, q| {
            let _ = g::<B>(p, q);
        }))
    }
}

impl Pick for B {
    const ID: u8 = 2;
    fn next() -> Option<fn(&mut u8, &mut u8)> {
        None
    }
    fn next_dyn() -> Option<Box<dyn Fn(&mut u8, &mut u8)>> {
        None
    }
}

fn call_b(p: &mut u8, q: &mut u8) {
    let _ = f::<B>(p, q);
}

#[kani::modifies(p)]
#[kani::ensures(|_| *p == T::ID)]
fn f<T: Pick>(p: &mut u8, q: &mut u8) -> Option<fn(&mut u8, &mut u8)> {
    *p = T::ID;
    if T::ID == 2 {
        // Outside the frame of `f::<B>`.
        *q = 9;
    }
    T::next()
}

#[kani::proof_for_contract(f)]
fn escape_fn_ptr() {
    let (mut p, mut q): (u8, u8) = (kani::any(), kani::any());
    if let Some(next) = f::<A>(&mut p, &mut q) {
        next(&mut p, &mut q);
    }
}

#[kani::proof_for_contract(f)]
fn only_b() {
    let (mut p, mut q): (u8, u8) = (kani::any(), kani::any());
    f::<B>(&mut p, &mut q);
}

// The same with a boxed closure (a trait object) instead of a function pointer.
#[kani::modifies(p)]
#[kani::ensures(|_| *p == T::ID)]
fn g<T: Pick>(p: &mut u8, q: &mut u8) -> Option<Box<dyn Fn(&mut u8, &mut u8)>> {
    *p = T::ID;
    if T::ID == 2 {
        *q = 9;
    }
    T::next_dyn()
}

#[kani::proof_for_contract(g)]
fn escape_dyn() {
    let (mut p, mut q): (u8, u8) = (kani::any(), kani::any());
    if let Some(next) = g::<A>(&mut p, &mut q) {
        next(&mut p, &mut q);
    }
}

#[kani::modifies(p)]
#[kani::ensures(|_| *p == 1)]
fn set(p: &mut u8) {
    *p = 1;
}

#[kani::proof_for_contract(set)]
fn once() {
    let mut p = kani::any();
    set(&mut p);
}

#[kani::proof_for_contract(set)]
fn twice() {
    let mut p = kani::any();
    set(&mut p);
    set(&mut p);
}
