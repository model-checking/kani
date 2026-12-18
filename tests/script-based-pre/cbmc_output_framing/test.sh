#!/usr/bin/env bash
# Copyright Kani Contributors
# SPDX-License-Identifier: Apache-2.0 OR MIT

set -euo pipefail
export NO_COLOR=1

check_cbmc_args() {
    local cbmc_status=$1 cbmc_arg=$2 status=0 output
    output=$(kani harnesses.rs -Z unstable-options --jobs 1 --cbmc-args "$cbmc_arg" 2>&1) || status=$?
    printf '%s\n' "$output"
    [[ $status == 1 ]]
    [[ $(grep -Fxc "CBMC failed with status $cbmc_status" <<< "$output") == 2 ]]
    [[ $(grep -Fxc 'VERIFICATION:- FAILED' <<< "$output") == 2 ]]
    grep -Fxq 'Manual Harness Summary:' <<< "$output"
    grep -Fxq 'Verification failed for - first' <<< "$output"
    grep -Fxq 'Verification failed for - second' <<< "$output"
    grep -Fxq 'Complete - 0 successfully verified harnesses, 2 failures, 2 total.' <<< "$output"
    if [[ $cbmc_arg == --no-such-flag ]]; then
        [[ $(grep -Fc 'Unknown option: --no-such-flag' <<< "$output") == 2 ]]
    fi
}

check_cbmc_args 64 --no-such-flag
# CBMC succeeds on these harnesses in XML mode. Kani still needs a JSON-UI report.
check_cbmc_args 0 --xml-ui
