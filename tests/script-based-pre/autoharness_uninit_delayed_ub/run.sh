#!/usr/bin/env bash
# Copyright Kani Contributors
# SPDX-License-Identifier: Apache-2.0 OR MIT

# The delayed UB analysis of `-Z uninit-checks` used to crash the compiler on these reproducers:
# with "Failed to resolve `kani::Arbitrary::any`" (https://github.com/model-checking/kani/issues/4851)
# and with `Option::unwrap()` on a `None` value (https://github.com/model-checking/kani/issues/4852).

set -euo pipefail
export RUSTFLAGS="--edition=2021"
kani autoharness -Z autoharness -Z uninit-checks --output-format=regular \
    --run-sanity-checks -Z unstable-options unit_struct_method.rs
kani autoharness -Z autoharness -Z uninit-checks --output-format=regular parse_float.rs
