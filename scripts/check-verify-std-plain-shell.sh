#!/usr/bin/env bash
# Copyright Kani Contributors
# SPDX-License-Identifier: Apache-2.0 OR MIT

# Run `kani verify-std` from a plain shell, as users and verify-rust-std run it.
#
# Kani's regression suite runs under `cargo run`, which sets `RUSTC_BOOTSTRAP=1` from
# `.cargo/config.toml`, and its child processes inherit it. So the suite cannot tell whether
# kani-driver itself sets `RUSTC_BOOTSTRAP=1` for the cargo commands it runs. Without it, a stable
# toolchain rejects `-Z build-std` and the library's unstable features.
#
# This script sets `RUSTC_BOOTSTRAP=-1`, which makes a nightly compiler reject unstable features
# like a stable one does, unless something sets it back to 1. That way it tests the same thing on
# nightly and on stable toolchains.
#
# Usage: scripts/check-verify-std-plain-shell.sh (after `cargo build-dev`)

set -eu

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" > /dev/null 2>&1 && pwd)"
KANI_DIR="$(dirname "${SCRIPT_DIR}")"
WORK_DIR="$(mktemp -d)"
trap 'rm -rf "${WORK_DIR}"' EXIT

# Copy the library sources of Kani's toolchain. Ignore an inherited `RUSTUP_TOOLCHAIN`, as the
# `verify-std` call below does, so that this is the toolchain of `rust-toolchain.toml`.
SYSROOT="$(cd "${KANI_DIR}" && env -u RUSTUP_TOOLCHAIN rustc --print sysroot)"
cp -r "${SYSROOT}/lib/rustlib/src/rust/library" "${WORK_DIR}/library"

cat >> "${WORK_DIR}/library/core/src/lib.rs" << 'EOF'

#[cfg(kani)]
kani_core::kani_lib!(core);

#[cfg(kani)]
#[unstable(feature = "kani", issue = "none")]
pub mod verify_plain_shell {
    #[crate::kani::proof]
    fn check_checked_add() {
        let x: u8 = crate::kani::any();
        let y: u8 = crate::kani::any();
        crate::kani::assume(x < 100 && y < 100);
        assert!(x.checked_add(y).is_some());
    }
}
EOF

echo "Run kani verify-std with RUSTC_BOOTSTRAP=-1"
OUTPUT="${WORK_DIR}/verify-std.log"
set +e
env -u CARGO -u RUSTC -u RUSTUP_TOOLCHAIN RUSTC_BOOTSTRAP=-1 \
  "${KANI_DIR}/scripts/kani" verify-std -Z unstable-options "${WORK_DIR}/library" \
  --target-dir "${WORK_DIR}/target" --harness verify_plain_shell::check_checked_add \
  > "${OUTPUT}" 2>&1
status=$?
set -e

if [[ ${status} -ne 0 ]] || ! grep -q "^VERIFICATION:- SUCCESSFUL" "${OUTPUT}"; then
  tail -n 50 "${OUTPUT}"
  echo "FAILED: kani verify-std from a plain shell (exit status ${status})"
  exit 1
fi
grep "^VERIFICATION:-" "${OUTPUT}"
echo "PASSED: kani verify-std from a plain shell"
