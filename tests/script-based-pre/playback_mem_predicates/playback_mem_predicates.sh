#!/usr/bin/env bash
# Copyright Kani Contributors
# SPDX-License-Identifier: Apache-2.0 OR MIT
# Test that concrete playback of a harness that calls a memory predicate fails with a clear
# message instead of hanging.
set -o pipefail
set -o nounset

RS_FILE="modified.rs"
cp original.rs ${RS_FILE}

echo "[TEST] Generate test..."
kani ${RS_FILE} -Z mem-predicates -Z concrete-playback --concrete-playback=inplace

echo "[TEST] Run test..."
kani playback -Z concrete-playback -Z mem-predicates ${RS_FILE} -- kani_concrete_playback

# Cleanup
rm ${RS_FILE}
