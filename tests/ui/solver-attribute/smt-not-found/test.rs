// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Checks that Kani errors out before running CBMC if the program of the
//! specified SMT solver is not found (CBMC would end every property with
//! status ERROR). This relies on bitwuzla not being installed, as
//! `tests/expected/smt-solver-error-status` did before.

#[kani::proof]
#[kani::solver(bitwuzla)]
fn check() {
    assert!(false);
}
