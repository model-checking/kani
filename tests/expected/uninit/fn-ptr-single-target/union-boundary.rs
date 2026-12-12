// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks

//! Pass union shadow state across the indirect call in each direction independently.

#[repr(C)]
union Bytes {
    low: u16,
    full: u32,
}

#[inline(never)]
fn read_argument(value: Bytes) -> u32 {
    unsafe { value.full }
}

#[inline(never)]
fn partial_result(value: u16) -> Bytes {
    Bytes { low: value }
}

#[inline(never)]
fn full_result(value: u32) -> Bytes {
    Bytes { full: value }
}

const READ: fn(Bytes) -> u32 = read_argument;
const PARTIAL: fn(u16) -> Bytes = partial_result;
const FULL: fn(u32) -> Bytes = full_result;

#[kani::proof]
fn argument_uninitialized() {
    // The caller stores the union shadow; the failing load of its bytes is in read_argument.
    let value = Bytes { low: kani::any() };
    let _read = READ(value);
}

#[kani::proof]
fn argument_initialized() {
    let input = kani::any();
    let value = Bytes { full: input };
    assert_eq!(READ(value), input);
}

#[kani::proof]
fn return_uninitialized() {
    // The callee takes a scalar. The only failing union read is after loading the return shadow.
    let value = PARTIAL(kani::any());
    let _read = unsafe { value.full };
}

#[kani::proof]
fn return_initialized() {
    let input = kani::any();
    let value = FULL(input);
    assert_eq!(unsafe { value.full }, input);
}
