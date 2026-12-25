// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zc-ffi --c-lib tests/expected/function-contract/side-effects/foreign_pointer_identity.c

//! In a harness that evaluates clauses, a foreign function taken as a function pointer is still
//! the address of the function: it is equal to the Rust function that defines its symbol, and to
//! the pointer that C code gives for the same C function. Kani used to give the address of a
//! wrapper there, so that these assertions failed and their negations verified. A clause may call
//! a foreign declaration through a pointer of the Rust ABI if a Rust function of the crate
//! defines its symbol: the call runs that body, which is checked.

#[unsafe(no_mangle)]
pub extern "C" fn kani_identity_local(x: u32) -> u32 {
    x.wrapping_add(1)
}

#[unsafe(no_mangle)]
pub fn kani_identity_local_rust(x: u32) -> u32 {
    x.wrapping_add(1)
}

mod decl {
    unsafe extern "C" {
        #[link_name = "kani_identity_local"]
        pub fn local(x: u32) -> u32;
        pub fn kani_identity_c_inc(x: u32) -> u32;
        pub fn kani_identity_c_inc_ptr() -> *const ();
    }
    unsafe extern "Rust" {
        #[link_name = "kani_identity_local_rust"]
        pub fn local_rust(x: u32) -> u32;
    }
}

#[inline(never)]
fn call(f: unsafe fn(u32) -> u32, x: u32) -> u32 {
    unsafe { f(x) }
}

#[kani::requires(x < 100)]
fn f(x: u32) -> u32 {
    x
}

#[kani::requires(call(decl::local_rust, x) == x + 1)]
fn g(x: u32) -> u32 {
    x
}

#[kani::proof_for_contract(f)]
fn local_symbol() {
    let a: extern "C" fn(u32) -> u32 = kani_identity_local;
    let b: unsafe extern "C" fn(u32) -> u32 = decl::local;
    f(kani::any());
    assert!(a as usize == b as usize);
    let branch = if a as usize == b as usize { 1 } else { 2 };
    assert!(branch == 1);
}

#[kani::proof_for_contract(f)]
fn c_symbol() {
    let a: unsafe extern "C" fn(u32) -> u32 = decl::kani_identity_c_inc;
    let b = unsafe { decl::kani_identity_c_inc_ptr() };
    f(kani::any());
    assert!(a as *const () == b);
}

#[kani::proof_for_contract(g)]
fn local_body_through_pointer() {
    // A direct call, so that the body is part of the program (see `extern_rust_hook.rs`).
    let _ = kani_identity_local_rust(0);
    g(kani::any_where(|x: &u32| *x < 100));
}
