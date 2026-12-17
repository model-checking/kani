#!/usr/bin/env bash
# Copyright Kani Contributors
# SPDX-License-Identifier: Apache-2.0 OR MIT
# Test that concrete playback -Z concrete-playback executes as expected
set -o pipefail
set -o nounset

# Run Kani as a user would, outside `cargo run`. Compiletest inherits `RUSTC_BOOTSTRAP=1` from
# `.cargo/config.toml`, which would hide a missing `RUSTC_BOOTSTRAP` in Kani's own cargo and
# kani-compiler calls. `-1` makes a nightly toolchain reject unstable options like a beta or stable
# one does, so this also catches it on nightly.
export RUSTC_BOOTSTRAP=-1

RS_FILE="modified.rs"
cp original.rs ${RS_FILE}

echo "[TEST] Generate test..."
kani ${RS_FILE} -Z concrete-playback --concrete-playback=inplace

echo "[TEST] Only codegen test..."
kani playback -Z concrete-playback --only-codegen ${RS_FILE} -- kani_concrete_playback

echo "[TEST] Run test..."
kani playback -Z concrete-playback ${RS_FILE} -- kani_concrete_playback

echo "[TEST] Json format..."
kani playback -Z concrete-playback ${RS_FILE} --only-codegen --message-format=json -- kani_concrete_playback

# Cleanup
rm ${RS_FILE}
