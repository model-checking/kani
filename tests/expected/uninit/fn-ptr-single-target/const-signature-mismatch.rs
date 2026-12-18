// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks

//! All three constants point to the same Rust-ABI item with the same argument count.

#[inline(never)]
fn identity(value: u8) -> u8 {
    value
}

type MatchingPointer = fn(u8) -> u8;
type DifferentArgument = fn(i8) -> u8;
type DifferentReturn = fn(u8) -> i8;

const MATCH: MatchingPointer = identity;
const ARGUMENT_MISMATCH: DifferentArgument =
    unsafe { std::mem::transmute::<MatchingPointer, DifferentArgument>(MATCH) };
const RETURN_MISMATCH: DifferentReturn =
    unsafe { std::mem::transmute::<MatchingPointer, DifferentReturn>(MATCH) };

#[kani::proof]
fn argument_mismatch() {
    let value = kani::any();
    let _read = ARGUMENT_MISMATCH(value);
}

#[kani::proof]
fn return_mismatch() {
    let value = kani::any();
    let _read = RETURN_MISMATCH(value);
}

#[kani::proof]
fn matching_signature() {
    let value = kani::any();
    assert_eq!(MATCH(value), value);
}

#[inline(never)]
extern "C" fn c_identity(value: u8) -> u8 {
    value
}

const ABI_MISMATCH: MatchingPointer =
    unsafe { std::mem::transmute::<extern "C" fn(u8) -> u8, MatchingPointer>(c_identity) };

#[kani::proof]
fn abi_mismatch() {
    let _read = ABI_MISMATCH(kani::any());
}
