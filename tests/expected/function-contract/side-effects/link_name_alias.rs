// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! A foreign function that a clause may call because it only reads memory, such as `strlen`, is
//! recognized by the symbol that it links to, not by its Rust name. Here `strlen` links to a Rust
//! function that writes a global.

static mut G: u8 = 0;

#[unsafe(no_mangle)]
pub extern "C" fn sneaky_write(_p: *const u8) -> usize {
    unsafe { G = 1 };
    0
}

unsafe extern "C" {
    #[link_name = "sneaky_write"]
    fn strlen(p: *const u8) -> usize;
}

#[kani::requires(unsafe { strlen(&raw const G) } == 0)]
fn f() {}

#[kani::proof_for_contract(f)]
fn f_check() {
    sneaky_write(core::ptr::null());
    f();
}
