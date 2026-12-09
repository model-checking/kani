// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks

//! A value containing a union that a `move` closure captures keeps its initialization state in
//! the closure. The `_ok` harnesses must verify; the `_ub` harnesses read uninitialized memory and
//! must be reported.

use std::mem::MaybeUninit;

#[kani::proof]
fn move_closure_ok() {
    let value: u8 = kani::any();
    let slot = MaybeUninit::new(value);
    let read = move || unsafe { slot.assume_init() };
    assert!(read() == value);
}

#[kani::proof]
fn move_closure_u64_ok() {
    let value: u64 = kani::any();
    let slot = MaybeUninit::new(value);
    let read = move || unsafe { slot.assume_init() };
    assert!(read() == value);
}

/// `assume_init_read` reads the capture in place, through a reference to it.
#[kani::proof]
fn move_closure_assume_init_read_ok() {
    let value: u8 = kani::any();
    let slot = MaybeUninit::new(value);
    let read = move || unsafe { slot.assume_init_read() };
    assert!(read() == value);
}

/// The union is the second capture, after a value without unions.
#[kani::proof]
fn move_closure_second_capture_ok() {
    let tag: u32 = kani::any();
    let value: u8 = kani::any();
    let slot = MaybeUninit::new(value);
    let read = move || tag as u64 + unsafe { slot.assume_init() } as u64;
    assert!(read() == tag as u64 + value as u64);
}

/// The union is the second capture but, being more aligned, is placed before the `u8` in memory:
/// the field order differs from the layout order.
#[kani::proof]
fn move_closure_reordered_captures_ok() {
    let tag: u8 = kani::any();
    let value: u64 = kani::any();
    let slot = MaybeUninit::new(value);
    let read = move || (tag, unsafe { slot.assume_init() });
    assert!(read() == (tag, value));
}

#[kani::proof]
fn move_closure_reordered_captures_ub() {
    let tag: u8 = kani::any();
    let slot = MaybeUninit::<u64>::uninit();
    let read = move || (tag, unsafe { slot.assume_init() });
    let _ = read();
}

#[kani::proof]
fn move_closure_uninit_ub() {
    let slot = MaybeUninit::<u8>::uninit();
    let read = move || unsafe { slot.assume_init() };
    let _ = read();
}

/// A captured buffer with one initialized element: reading it is fine.
#[kani::proof]
fn move_closure_partly_initialized_ok() {
    let value: u8 = kani::any();
    let mut slots = [MaybeUninit::<u8>::uninit(); 2];
    slots[0] = MaybeUninit::new(value);
    let read = move || unsafe { slots[0].assume_init() };
    assert!(read() == value);
}

/// Reading the other element of the same buffer is reported.
#[kani::proof]
fn move_closure_partly_initialized_ub() {
    let value: u8 = kani::any();
    let mut slots = [MaybeUninit::<u8>::uninit(); 2];
    slots[0] = MaybeUninit::new(value);
    let read = move || unsafe { slots[1].assume_init() };
    let _ = read();
}

/// A closure that captures by reference reads the original value.
#[kani::proof]
fn ref_closure_ok() {
    let value: u8 = kani::any();
    let slot = MaybeUninit::new(value);
    let read = || unsafe { slot.assume_init() };
    assert!(read() == value);
}

struct Wrapper(MaybeUninit<u8>);

#[kani::proof]
fn struct_field_ok() {
    let value: u8 = kani::any();
    let wrapper = Wrapper(MaybeUninit::new(value));
    assert!(unsafe { wrapper.0.assume_init() } == value);
}
