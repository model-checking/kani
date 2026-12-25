#!/usr/bin/env bash
# Copyright Kani Contributors
# SPDX-License-Identifier: Apache-2.0 OR MIT

set +e

# Run Kani as a user would, outside `cargo run`. Compiletest inherits `RUSTC_BOOTSTRAP=1` from
# `.cargo/config.toml`, which would hide a missing `RUSTC_BOOTSTRAP` in Kani's own cargo and
# kani-compiler calls. `-1` makes a nightly toolchain reject unstable options like a beta or stable
# one does, so this also catches it on nightly.
export RUSTC_BOOTSTRAP=-1

pushd sample_crate > /dev/null
cargo clean

echo "[TEST] Only codegen test..."
cargo kani playback -Z concrete-playback --only-codegen -- kani_concrete_playback

echo "[TEST] Only codegen test..."
output=$(cargo kani playback -Z concrete-playback --only-codegen --message-format=json -- kani_concrete_playback)

# Cargo may generate 2 artifacts, one for the library and one for tests.
executable=$(echo ${output} |
    jq 'select(.reason == "compiler-artifact") | select(.executable != null) | .executable')

# Only the file name is asserted on: the directory cargo puts the executable in is cargo's to
# choose, and it changed in cargo 1.99 (artifacts moved out of `debug/deps`).
echo "[TEST] Executable"
echo ${executable}

cargo clean
popd > /dev/null
