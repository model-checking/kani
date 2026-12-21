#!/usr/bin/env bash
# Copyright Kani Contributors
# SPDX-License-Identifier: Apache-2.0 OR MIT

# `--only-instrument` writes the goto binary Kani would give CBMC, without running CBMC.
# CBMC on that binary must give Kani's verdicts, including the `modifies` violation that only
# the contract instrumentation detects. The harnesses need none of the options Kani passes to
# CBMC, and reachability checks are off because Kani, not CBMC, interprets them.
set -eu
trap 'rm -f ./*.instrumented.out' EXIT

out=$(kani contracts.rs -Z unstable-options -Z function-contracts --only-instrument \
    --no-assertion-reach-checks)
echo "$out"
if grep -q VERIFICATION <<< "$out"; then
    echo "error: --only-instrument ran CBMC"
    exit 1
fi

for harness in check_increment check_increment_and_reset; do
    file=$(sed -n "s/^Instrumented ${harness}: //p" <<< "$out")
    [ -f "$file" ] || { echo "error: no instrumented binary for ${harness}"; exit 1; }
    echo "${harness}: $(cbmc "$file" 2>&1 | grep -E '^VERIFICATION (SUCCESSFUL|FAILED)$' || true)"
done
