// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks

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
    let _read = READ(Bytes { low: kani::any() });
}

#[kani::proof]
fn initialized_argument_and_return() {
    let input = kani::any();
    assert_eq!(READ(Bytes { full: input }), input);
    assert_eq!(unsafe { FULL(input).full }, input);
}

#[kani::proof]
fn return_uninitialized() {
    let value = PARTIAL(kani::any());
    let _read = unsafe { value.full };
}
