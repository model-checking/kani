// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! A clause that calls a foreign function through a function pointer. The call is indirect, and
//! Kani cannot see the code of a foreign function, so a call through a pointer with a foreign ABI
//! is forbidden in a clause. Here the declaration links to a Rust function that writes a global.

static mut G: u8 = 0;

#[unsafe(no_mangle)]
pub extern "C" fn foreign_writer(_p: *const u8) -> usize {
    unsafe { G = 1 };
    0
}

unsafe extern "C" {
    #[link_name = "foreign_writer"]
    fn writer(p: *const u8) -> usize;
}

#[inline(never)]
fn call_ptr(fp: unsafe extern "C" fn(*const u8) -> usize) -> usize {
    unsafe { fp(core::ptr::null()) }
}

#[kani::requires(call_ptr(writer) == 0)]
fn f() {}

#[kani::proof_for_contract(f)]
fn f_check() {
    foreign_writer(core::ptr::null());
    f();
}
