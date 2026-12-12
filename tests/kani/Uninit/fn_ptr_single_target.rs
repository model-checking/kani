// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks

//! Calls through a function pointer with a single proven target are checked as calls to that
//! target. These are the safe counterparts of `expected/uninit/fn-ptr-single-target`: each target
//! initializes every byte that is read later, and a plain call needs no delayed UB analysis.

/// Write a value with padding bytes over the `u128` behind `ptr`, then initialize all of it.
#[inline(never)]
fn write_full(ptr: *mut u128) {
    unsafe {
        *(ptr as *mut (u8, u32, u64)) = (4, 4, 4);
        *ptr = 7;
    }
}

const WRITE: fn(*mut u128) = write_full;

trait Writer {
    const WRITE: fn(*mut u128);
}

struct Full;

impl Writer for Full {
    const WRITE: fn(*mut u128) = write_full;
}

#[inline(never)]
fn write_with<W: Writer>(ptr: *mut u128) {
    (W::WRITE)(ptr)
}

fn read_own() -> u128 {
    let mut value: u128 = 0;
    write_full(&raw mut value);
    value
}

fn write_and_return(value: &mut u128) -> &mut u128 {
    write_full(value as *mut u128);
    value
}

fn double(x: u32) -> u32 {
    x.wrapping_mul(2)
}

fn add(a: u8, b: u8) -> u8 {
    a.wrapping_add(b)
}

// The copy intrinsic initializes the destination and creates an analysis target.
#[inline(never)]
fn seed() {
    let source = 7u8;
    let mut destination = 0u8;
    unsafe { std::ptr::copy_nonoverlapping(&source, &mut destination, 1) };
    assert!(destination == source);
}

#[kani::proof]
fn local_reify_initialized() {
    let mut value: u128 = 0;
    let write: fn(*mut u128) = write_full;
    write(&raw mut value);
    assert!(value == 7);
}

#[kani::proof]
fn const_initialized() {
    let mut value: u128 = 0;
    WRITE(&raw mut value);
    assert!(value == 7);
}

#[kani::proof]
fn assoc_const_initialized() {
    let mut value: u128 = 0;
    write_with::<Full>(&raw mut value);
    assert!(value == 7);
}

#[kani::proof]
fn callee_reads_own_initialized() {
    let read: fn() -> u128 = read_own;
    assert!(read() == 7);
}

#[kani::proof]
fn returned_alias_initialized() {
    let mut value: u128 = 0;
    let write: fn(&mut u128) -> &mut u128 = write_and_return;
    let alias = write(&mut value);
    assert!(*alias == 7);
}

#[kani::proof]
fn plain_call() {
    let function: fn(u32) -> u32 = double;
    let x: u32 = kani::any();
    assert!(function(x) == x.wrapping_mul(2));
}

#[kani::proof]
fn two_arguments() {
    let function: fn(u8, u8) -> u8 = add;
    assert!(function(1, 2) == 3);
}

/// The target is a constructor from another crate, whose body Kani builds.
#[kani::proof]
fn constructor_target() {
    seed();
    let wrap: fn(u8) -> Option<u8> = Some;
    assert!(wrap(1) == Some(1));
}
