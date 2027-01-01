// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks
// compile-flags: -Zmir-opt-level=2 -Zmir-move-elimination
//! Verify that `#[thread_local]` statics have their initial shadow-memory state populated from
//! their compile-time initializer under `-Z uninit-checks`: initialized bytes pass, padding and
//! `MaybeUninit::uninit()` bytes fail, and writes/deinitializations are not overwritten by
//! subsequent `ThreadLocalRef` accesses.

#![feature(thread_local)]

use std::cell::Cell;
use std::mem::MaybeUninit;

#[thread_local]
static WORD: u32 = 7;

#[thread_local]
static mut MUTABLE: u32 = 10;

#[thread_local]
static FLAG: bool = true;

#[thread_local]
static BYTES: [u8; 4] = [1, 2, 3, 4];

#[thread_local]
static ZST: () = ();

#[thread_local]
static MESSAGE: &str = "ok";

#[thread_local]
static PADDED: (u8, u16) = (1, 2);

#[thread_local]
static mut UNINIT: MaybeUninit<u32> = MaybeUninit::uninit();

#[thread_local]
static mut INIT_SLOT: MaybeUninit<u32> = MaybeUninit::new(42);

#[thread_local]
static CELL: Cell<u32> = Cell::new(1);

struct Wrapper<'a, T>(&'a T);

#[inline(never)]
fn get_wrapped<'a, T>(wrapper: &Wrapper<'a, T>) -> &'a T {
    wrapper.0
}

#[kani::proof]
fn check_read_initialized_thread_locals() {
    unsafe {
        assert_eq!(WORD, 7);
        let r = &mut MUTABLE;
        *r += 5;
        assert_eq!(*r, 15);
        assert!(*(&raw const FLAG));
        let bytes_ptr = &raw const BYTES as *const u8;
        assert_eq!(*bytes_ptr.add(0), 1);
        assert_eq!(*bytes_ptr.add(3), 4);
        let _ = *(&raw const ZST);
        assert_eq!(MESSAGE.len(), 2);
    }
}

#[kani::proof]
fn check_branching_thread_local_reads_succeed() {
    let cond: bool = kani::any();
    let value = unsafe { if cond { WORD } else { *(&raw const WORD) } };
    assert_eq!(value, 7);
}

#[kani::proof]
fn check_read_padded_thread_local_fields_succeeds() {
    unsafe {
        let p = &raw const PADDED;
        assert_eq!((*p).0, 1);
        assert_eq!((*p).1, 2);
    }
}

#[kani::proof]
fn check_read_padded_thread_local_padding_fails() {
    unsafe {
        let bytes = &raw const PADDED as *const [u8; size_of::<(u8, u16)>()];
        assert!((*bytes)[1] == 0);
    }
}

#[kani::proof]
fn check_read_uninit_thread_local_fails() {
    unsafe {
        let _ = UNINIT.assume_init_read();
    }
}

#[kani::proof]
fn check_write_then_read_uninit_thread_local_succeeds() {
    unsafe {
        let p = &mut UNINIT;
        *p = MaybeUninit::new(42);
        assert_eq!(p.assume_init_read(), 42);
    }
}

#[kani::proof]
fn check_overwrite_with_uninit_then_read_fails() {
    unsafe {
        let p = &mut INIT_SLOT;
        assert_eq!(p.assume_init_read(), 42);
        *p = MaybeUninit::uninit();
        let _ = p.assume_init_read();
    }
}

#[kani::proof]
fn check_conditional_overwrite_uninit_then_read_fails() {
    let cond: bool = kani::any();
    unsafe {
        let p = &mut INIT_SLOT;
        if cond {
            *p = MaybeUninit::uninit();
        }
        assert_eq!(p.assume_init_read(), 42);
    }
}

#[kani::proof]
fn check_wrapped_thread_local_under_mir_opts() {
    let wrapped = Wrapper(&CELL);
    assert_eq!(get_wrapped(&wrapped).get(), 1);
    CELL.set(9);
    assert_eq!(get_wrapped(&wrapped).get(), 9);
    let wrapped_word = Wrapper(&WORD);
    assert_eq!(*get_wrapped(&wrapped_word), 7);
}
