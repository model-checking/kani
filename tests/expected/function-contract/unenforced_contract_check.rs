// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! Kani enforces the frame of the instance of the function under verification that the harness
//! reaches first on the call graph. The call graph does not link an `extern` declaration to the
//! `#[no_mangle]` Rust function that defines it, but the program does. Here the call graph
//! reaches `call_b`, and so `f::<B>`, only through `f::<A>`, so Kani enforces the frame of
//! `f::<A>`. But the harness can call `call_b` first, through the declaration: then the first
//! and only check is the one of `f::<B>`, whose frame was not enforced. `extern_alias` used to
//! verify, although `f::<B>` writes `q` outside its frame (as `only_b` shows). A check that
//! starts on another instance than the enforced one now fails verification. Kani then checks
//! the contract of that instance, without its frame, so `extern_post` still reports its false
//! postcondition.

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

#[unsafe(no_mangle)]
pub extern "C" fn kani_test_call_b() {
    let (mut p, mut q) = (0u8, 0u8);
    f::<B>(&mut p, &mut q, false);
}

#[unsafe(no_mangle)]
pub extern "C" fn kani_test_call_h_b() {
    let mut p = 0u8;
    h::<B>(&mut p, false);
}

mod ffi {
    unsafe extern "C" {
        pub fn kani_test_call_b();
        pub fn kani_test_call_h_b();
    }
}

#[kani::modifies(p)]
#[kani::ensures(|_| *p == T::ID)]
fn f<T: Pick>(p: &mut u8, q: &mut u8, go: bool) {
    *p = T::ID;
    if T::ID == 2 {
        // Outside the frame of `f::<B>`.
        *q = 9;
    }
    if T::ID == 1 && go {
        kani_test_call_b()
    }
}

#[kani::proof_for_contract(f)]
fn only_b() {
    let (mut p, mut q) = (kani::any(), kani::any());
    f::<B>(&mut p, &mut q, false);
}

#[kani::proof_for_contract(f)]
fn only_a() {
    let (mut p, mut q) = (kani::any(), kani::any());
    f::<A>(&mut p, &mut q, false);
}

#[kani::proof_for_contract(f)]
fn extern_alias() {
    let (mut p, mut q) = (kani::any(), kani::any());
    if kani::any() {
        unsafe { ffi::kani_test_call_b() };
    } else {
        f::<A>(&mut p, &mut q, false);
    }
}

// The postcondition of `h::<B>` is false.
#[kani::modifies(p)]
#[kani::ensures(|_| *p == 1)]
fn h<T: Pick>(p: &mut u8, go: bool) {
    *p = T::ID;
    if T::ID == 1 && go {
        kani_test_call_h_b()
    }
}

#[kani::proof_for_contract(h)]
fn extern_post() {
    let mut p = kani::any();
    if kani::any() {
        unsafe { ffi::kani_test_call_h_b() };
    } else {
        h::<A>(&mut p, false);
    }
}
