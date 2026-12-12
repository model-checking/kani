// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing -Zmem-predicates -Zunstable-options --no-assert-contracts

use kani::mem::{can_dereference, same_allocation};

#[kani::ensures(|r| can_dereference(*r))]
fn return_readable(p: *const u8) -> *const u8 {
    p
}

#[kani::ensures(|r| same_allocation(*r, p) && can_dereference(*r))]
fn return_readable_in_allocation(p: *const u8) -> *const u8 {
    p
}

#[kani::proof_for_contract(return_readable)]
fn check_return_readable() {
    let value = 42;
    let _ = return_readable(&value);
}

#[kani::proof_for_contract(return_readable_in_allocation)]
fn check_return_readable_in_allocation() {
    let value = 42;
    let _ = return_readable_in_allocation(&value);
}

#[kani::proof]
#[kani::stub_verified(return_readable)]
fn check_without_allocation_guard() {
    let value = 42;
    let result = return_readable(&value);
    // The predicate can fail on unallocated memory (see issue #2690), and the
    // caller cannot prove this load is safe.
    let _read = unsafe { *result };
}

#[kani::proof]
#[kani::stub_verified(return_readable_in_allocation)]
fn check_with_allocation_guard() {
    let value = 42;
    let result = return_readable_in_allocation(&value);
    let read = unsafe { *result };
    kani::assert(read == value, "the stub result reads from the input allocation");
    kani::cover!(true, "the caller reaches the end after reading through the stub result");
}
