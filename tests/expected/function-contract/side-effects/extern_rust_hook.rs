// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! Dependency-inversion hooks, as in the custom backend of `getrandom` or in `critical-section`:
//! a crate declares a function `extern "Rust"`, and the application defines its symbol with
//! `#[no_mangle]`. A clause that calls such a declaration through a function pointer, which has
//! the Rust ABI, runs the Rust body: the body is clause code, and its writes are effects. (When
//! no Rust code calls the body, Kani reports the call to the foreign function as unsupported.)

static mut CALLS: u32 = 0;
static mut LOCKED: bool = false;

/// The application's backend for the hook of `backend::fill`.
#[unsafe(no_mangle)]
unsafe fn __kani_test_getrandom_custom(dest: *mut u8, len: usize) -> u32 {
    unsafe { CALLS = CALLS.wrapping_add(1) };
    if len > 0 {
        unsafe { *dest = 7 };
    }
    0
}

/// The application's implementation of the hook of `backend::with_lock`.
#[unsafe(no_mangle)]
unsafe fn __kani_test_critical_section_acquire() -> bool {
    unsafe { LOCKED = true };
    true
}

mod backend {
    unsafe extern "Rust" {
        #[link_name = "__kani_test_getrandom_custom"]
        pub fn getrandom_custom(dest: *mut u8, len: usize) -> u32;
        #[link_name = "__kani_test_critical_section_acquire"]
        pub fn acquire() -> bool;
    }

    #[inline(never)]
    pub fn fill(hook: unsafe fn(*mut u8, usize) -> u32) -> u8 {
        let mut byte = 0u8;
        let _ = unsafe { hook(&mut byte, 1) };
        byte
    }

    #[inline(never)]
    pub fn with_lock(hook: unsafe fn() -> bool) -> bool {
        unsafe { hook() }
    }
}

#[kani::requires(backend::fill(backend::getrandom_custom) == 7)]
fn random_requires() {}

#[kani::requires(backend::with_lock(backend::acquire))]
fn lock_requires() {}

#[kani::proof_for_contract(random_requires)]
fn random_check() {
    // The application also calls its backend directly.
    let _ = unsafe { __kani_test_getrandom_custom(core::ptr::null_mut(), 0) };
    unsafe { CALLS = 0 };
    random_requires();
}

#[kani::proof_for_contract(lock_requires)]
fn lock_check() {
    // The application also calls its implementation directly.
    let _ = unsafe { __kani_test_critical_section_acquire() };
    unsafe { LOCKED = false };
    lock_requires();
}
