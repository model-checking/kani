#!/usr/bin/env bash
# Copyright Kani Contributors
# SPDX-License-Identifier: Apache-2.0 OR MIT

# Check that Kani reports a harness as out of memory when CBMC's SAT solver runs out of memory,
# and that the other harnesses still run and the summary is printed. A real out-of-memory failure
# is hard to trigger reliably, so `bin/cbmc` prints what CBMC 6.11 prints in that case.
set -o nounset

REAL_CBMC=$(command -v cbmc)
export REAL_CBMC
export PATH=$(pwd)/bin:$PATH

kani solver_out_of_memory.rs
