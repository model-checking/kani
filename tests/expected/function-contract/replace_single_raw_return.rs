// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// Test that the caller can write through a raw pointer returned by a stub.
// Use 12 object bits to match the pointer encoding in the tuple test.
// kani-flags: -Zfunction-contracts -Zstubbing -Zunstable-options --no-assert-contracts --cbmc-args --object-bits 12

#[kani::ensures(|r| *r == dst.wrapping_add(1))]
fn next(dst: *mut u64) -> *mut u64 {
    dst.wrapping_add(1)
}

#[kani::proof_for_contract(next)]
fn check_single_raw_return() {
    let mut output = [0, 0];
    let dst = output.as_mut_ptr();
    let result = next(dst);
    kani::assert(
        result == dst.wrapping_add(1),
        "contract check: the pointer advances by one element",
    );
}

#[kani::proof]
#[kani::stub_verified(next)]
fn replace_single_raw_return() {
    let mut output = [0, 0];
    let dst = output.as_mut_ptr();
    let result = next(dst);
    unsafe { result.write(9) };
    kani::assert(
        output == [0, 9],
        "stub_verified: writing through the returned pointer updates the array",
    );
    kani::cover!(true, "stub_verified: the write is reachable");
}
