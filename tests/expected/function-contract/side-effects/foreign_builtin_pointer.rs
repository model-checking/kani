// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing -Zmem-predicates --harness memalign_stub --harness memset_stub --harness dealloc_contract --exact

//! A clause that calls, through a function pointer of the Rust ABI, a foreign declaration that
//! Kani links to a CBMC built-in (`posix_memalign`, `memset`) or to a function of its C library
//! (`__rust_dealloc`). Kani cannot instrument these bodies, so a foreign function taken as a
//! function pointer fails when a clause evaluation calls it. The `*_stub` harnesses assert what
//! only holds if the clause had its effect; `dealloc_contract` checks the contract.

static mut G: u8 = 0;

// `memset` and `free` with the Rust ABI need the deny-by-default lint
// `invalid_runtime_symbol_definitions` allowed: rustc knows their C signatures.
#[allow(invalid_runtime_symbol_definitions)]
unsafe extern "Rust" {
    fn memset(p: *mut u8, c: i32, n: usize) -> *mut u8;
    fn free(p: *mut u8);
}

// No lint for these. `__rust_dealloc` has the Rust ABI in std too.
unsafe extern "Rust" {
    fn __CPROVER_assume(c: bool);
    fn __rust_dealloc(p: *mut u8, size: usize, align: usize);
    fn posix_memalign(p: *mut *mut u8, align: usize, size: usize) -> i32;
}

#[inline(never)]
fn set_ptr(f: unsafe fn(*mut u8, i32, usize) -> *mut u8) -> bool {
    unsafe { f(&raw mut G, 1, 1) };
    true
}

#[inline(never)]
fn free_ptr(f: unsafe fn(*mut u8), p: *mut u8) -> bool {
    unsafe { f(p) };
    true
}

#[inline(never)]
fn assume_ptr(f: unsafe fn(bool), c: bool) -> bool {
    unsafe { f(c) };
    true
}

#[inline(never)]
fn dealloc_ptr(f: unsafe fn(*mut u8, usize, usize), p: *mut u8) -> bool {
    unsafe { f(p, 1, 1) };
    true
}

// memset through a Rust-ABI pointer writes G.
#[kani::requires(set_ptr(memset))]
fn f_memset() {}

// Control: a direct call of the same declaration.
#[kani::requires(unsafe { memset(&raw mut G, 1, 1) }.is_null() || true)]
fn f_memset_direct() {}

// free through a Rust-ABI pointer deallocates the caller's box.
#[kani::requires(free_ptr(free, p))]
fn f_free(p: *mut u8) {}

// __CPROVER_assume through a Rust-ABI pointer assumes x > 5.
#[kani::requires(assume_ptr(__CPROVER_assume, x > 5))]
fn f_assume(x: u8) {}

// __rust_dealloc (Rust ABI, as std declares it) through a pointer deallocates the caller's box.
#[kani::requires(dealloc_ptr(__rust_dealloc, p))]
fn f_dealloc(p: *mut u8) {}

// posix_memalign through a Rust-ABI pointer writes *pp.
#[inline(never)]
fn memalign_ptr(f: unsafe fn(*mut *mut u8, usize, usize) -> i32, pp: *mut *mut u8) -> bool {
    unsafe { f(pp, 8, 8) };
    true
}

#[kani::requires(memalign_ptr(posix_memalign, pp))]
fn f_memalign(pp: *mut *mut u8) {}

// Control: a direct call of __rust_dealloc.
#[kani::requires({ unsafe { __rust_dealloc(p, 1, 1) }; true })]
fn f_dealloc_direct(p: *mut u8) {}

#[kani::proof_for_contract(f_memset)]
fn memset_contract() {
    unsafe { G = 0 };
    f_memset();
}

#[kani::proof]
#[kani::stub_verified(f_memset)]
fn memset_stub() {
    unsafe { G = 0 };
    f_memset();
    assert!(unsafe { G } == 1, "only the clause wrote G");
}

#[kani::proof_for_contract(f_memset_direct)]
fn memset_direct_contract() {
    unsafe { G = 0 };
    f_memset_direct();
}

#[kani::proof_for_contract(f_free)]
fn free_contract() {
    let p = Box::into_raw(Box::new(7u8));
    f_free(p);
}

#[kani::proof]
#[kani::stub_verified(f_free)]
fn free_stub() {
    let p = Box::into_raw(Box::new(7u8));
    f_free(p);
    // The real f_free leaves the box allocated: only the clause freed it.
    assert!(!kani::mem::can_dereference(p as *const u8), "only the clause freed p");
}

#[kani::proof_for_contract(f_assume)]
fn assume_contract() {
    let x: u8 = kani::any();
    f_assume(x);
}

#[kani::proof]
#[kani::stub_verified(f_assume)]
fn assume_stub() {
    let x: u8 = kani::any();
    f_assume(x);
    assert!(x > 5, "only the clause assumed x > 5");
}

#[kani::proof_for_contract(f_dealloc)]
fn dealloc_contract() {
    let p = Box::into_raw(Box::new(7u8));
    f_dealloc(p);
}

#[kani::proof_for_contract(f_dealloc_direct)]
fn dealloc_direct_contract() {
    let p = Box::into_raw(Box::new(7u8));
    f_dealloc_direct(p);
}

#[kani::proof_for_contract(f_memalign)]
fn memalign_contract() {
    let mut q: *mut u8 = core::ptr::null_mut();
    f_memalign(&raw mut q);
}

#[kani::proof]
#[kani::stub_verified(f_memalign)]
fn memalign_stub() {
    let mut q: *mut u8 = core::ptr::null_mut();
    f_memalign(&raw mut q);
    assert!(!q.is_null(), "only the clause wrote q");
}

// With `--cbmc-args --memory-leak-check`: the effect-free program leaks the box, but the clause
// freed it through the pointer, so the leak is not reported.
#[kani::proof]
#[kani::stub_verified(f_dealloc)]
fn dealloc_stub_leak() {
    let p = Box::into_raw(Box::new(7u8));
    f_dealloc(p);
}

// Control: the same program without the contract leaks.
#[kani::proof]
fn leak_control() {
    let p = Box::into_raw(Box::new(7u8));
    let _ = p;
}
