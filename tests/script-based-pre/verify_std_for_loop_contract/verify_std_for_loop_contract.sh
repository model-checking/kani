#!/usr/bin/env bash
# Copyright Kani Contributors
# SPDX-License-Identifier: Apache-2.0 OR MIT

# Test that `for`-loop contracts rewrite `KaniIter::first`/`nth` pattern bindings under
# `kani verify-std`, where `KaniIter` is `core::kani::KaniIter` rather than `kani::KaniIter`.

set +e

TMP_DIR="tmp_dir"

rm -rf "${TMP_DIR}"
mkdir "${TMP_DIR}"

echo "[TEST] Copy standard library from the current toolchain"
SYSROOT=$(rustc --print sysroot)
STD_PATH="${SYSROOT}/lib/rustlib/src/rust/library"
cp -r "${STD_PATH}" "${TMP_DIR}"

echo "[TEST] Modify library"
cp "${TMP_DIR}/library/core/src/lib.rs" "${TMP_DIR}/core_lib.rs"
echo '#![cfg_attr(kani, feature(proc_macro_hygiene))]' > "${TMP_DIR}/library/core/src/lib.rs"
cat "${TMP_DIR}/core_lib.rs" >> "${TMP_DIR}/library/core/src/lib.rs"
cat verify_for_loop.rs >> "${TMP_DIR}/library/core/src/lib.rs"

echo "[TEST] Run kani verify-std with -Z loop-contracts"
kani verify-std \
    -Z unstable-options \
    "${TMP_DIR}/library" \
    --target-dir "${TMP_DIR}/target" \
    -Z loop-contracts \
    -Z mem-predicates \
    --output-format=terse

rm -rf "${TMP_DIR}"
