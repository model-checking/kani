#!/usr/bin/env bash
# Copyright Kani Contributors
# SPDX-License-Identifier: Apache-2.0 OR MIT
set -euo pipefail
status=0
kani autoharness -Z autoharness -Z uninit-checks --output-format=regular \
    --include-pattern 'via_fn_ptr|other_function' main.rs || status=$?
[[ "$status" == 1 ]]
