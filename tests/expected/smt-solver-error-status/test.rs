// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z unstable-options --cbmc-args --external-smt2-solver false

//! Regression test for issue #4519.
//! Ensures that Kani properly handles the ERROR status returned by CBMC
//! when using SMT solvers (z3, bitwuzla, cvc5) instead of panicking with:
//! "unknown variant `ERROR`, expected one of `FAILURE`, `COVERED`, ..."
//! CBMC runs `false` as the SMT solver here, which fails, so every property
//! ends with status ERROR. (A solver program that is not in PATH is reported
//! before CBMC runs: see `tests/ui/solver-attribute/smt-not-found`.)

#[kani::proof]
#[kani::solver(bitwuzla)]
pub fn check_smt_solver_error_status() {
    assert!(false);
}
