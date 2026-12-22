#!/usr/bin/env bash
# Copyright Kani Contributors
# SPDX-License-Identifier: Apache-2.0 OR MIT

# When Kani verifies the standard library, `core` holds both the Kani library and the code under
# verification. A function of `core` that copies the `kanitool::fn_marker` of a Kani function is
# a compile error: otherwise one of the two functions would lose the hook.

set +e

TMP_DIR="tmp_dir"
rm -rf ${TMP_DIR}
mkdir ${TMP_DIR}

SYSROOT=$(rustc --print sysroot)
cp -r "${SYSROOT}/lib/rustlib/src/rust/library" "${TMP_DIR}"
cat duplicate_core.rs >> ${TMP_DIR}/library/core/src/lib.rs

kani verify-std \
    -Z unstable-options \
    "${TMP_DIR}/library" \
    --target-dir "${TMP_DIR}/target" \
    --harness verify_duplicate::assert_false > ${TMP_DIR}/out.log 2>&1
echo "exit status: $?"
grep -E "both have the Kani marker|is defined here|VERIFICATION:-" ${TMP_DIR}/out.log

rm -r ${TMP_DIR}
