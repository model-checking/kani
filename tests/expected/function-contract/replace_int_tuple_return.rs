// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// Test that a stub can still return a tuple of integers allowed by the contract.
// kani-flags: -Zfunction-contracts -Zstubbing -Zunstable-options --no-assert-contracts

#[kani::ensures(|r| r.0 == input && r.1 <= 1)]
fn pair(input: u64) -> (u64, u8) {
    (input, 0)
}

#[kani::proof_for_contract(pair)]
fn check_int_tuple_return() {
    let input = kani::any();
    let result = pair(input);
    kani::assert(result == (input, 0), "contract check: the function returns the input and zero");
}

#[kani::proof]
#[kani::stub_verified(pair)]
fn replace_int_tuple_return() {
    let input = kani::any();
    let result = pair(input);
    kani::assert(
        result.0 == input && result.1 <= 1,
        "stub_verified: the result satisfies the postcondition",
    );
    kani::cover!(result.1 == 0, "stub_verified: the second field can be 0");
    kani::cover!(result.1 == 1, "stub_verified: the second field can be 1");
}
