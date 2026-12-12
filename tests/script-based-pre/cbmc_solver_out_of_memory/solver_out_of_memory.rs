// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! The fake `cbmc` reports that the solver ran out of memory for `solver_runs_out_of_memory`
//! and runs the real CBMC for `verifies`.

#[kani::proof]
fn verifies() {
    let x: u8 = kani::any();
    assert!(x as u16 <= 255);
}

#[kani::proof]
fn solver_runs_out_of_memory() {
    let x: u8 = kani::any();
    kani::assume(x < 20);
    assert!(x < 20);
}
