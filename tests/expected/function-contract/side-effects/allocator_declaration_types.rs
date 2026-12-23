// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! `malloc` and `free` declared with integer types instead of pointer types. They link to the
//! allocator functions, but the clause effect check can only track the memory of a pointer. Kani
//! used to panic on such a declaration in a clause ("unexpected pointer type `usize` in clause
//! instrumentation"). A clause that calls one now fails like a clause that calls any other
//! foreign function, and the calls outside of a clause are unchanged.

extern "C" {
    fn malloc(size: usize) -> usize;
    fn free(ptr: usize);
}

#[kani::requires(unsafe { let p = malloc(4); free(p); true })]
fn f() -> u32 {
    0
}

#[kani::proof_for_contract(f)]
fn check_f() {
    f();
}

#[kani::proof]
fn caller() {
    f();
}

#[kani::proof]
fn outside_clause() {
    unsafe {
        let p = malloc(4);
        free(p);
    }
}
