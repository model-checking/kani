// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
//! Check thread locals of type `bool`. Kani used the type of the static as the type of the pointer
//! to it, and cast that pointer to `bool`, which crashed the compiler:
//! <https://github.com/model-checking/kani/issues/5368>.
#![feature(thread_local)]
#![allow(static_mut_refs)]

#[thread_local]
static mut MUTABLE: bool = false;

#[thread_local]
static IMMUTABLE: bool = true;

thread_local! {
    static CONST_INIT: bool = const { true };
}

#[kani::proof]
fn check_read_and_write() {
    let value: bool = kani::any();
    unsafe {
        assert!(!MUTABLE);
        MUTABLE = value;
        assert_eq!(MUTABLE, value);
    }
}

#[kani::proof]
fn check_write_through_reference() {
    unsafe {
        let flag = &mut MUTABLE;
        *flag = !*flag;
        assert!(MUTABLE);
    }
}

#[kani::proof]
fn check_immutable() {
    let flag: &bool = &IMMUTABLE;
    assert!(*flag);
}

#[kani::proof]
fn check_thread_local_macro() {
    CONST_INIT.with(|flag| assert!(*flag));
}

/// The value is `false`, so the assertion has to fail. If the reads were vacuous, the harnesses above
/// would still pass, but not this one.
#[kani::proof]
#[kani::should_panic]
fn check_wrong_value_is_reported() {
    assert!(unsafe { MUTABLE });
}
