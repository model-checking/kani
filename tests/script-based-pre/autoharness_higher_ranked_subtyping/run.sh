#!/usr/bin/env bash
# Copyright Kani Contributors
# SPDX-License-Identifier: Apache-2.0 OR MIT

# A value whose type is a higher-ranked subtype of the expected type used to crash the compiler,
# as a call result with "assign statement with unequal types"
# (https://github.com/model-checking/kani/issues/5427) and as a call argument with "Function call
# does not type check" (https://github.com/model-checking/kani/issues/5428).
kani autoharness -Z autoharness --output-format=regular call_result.rs
# `deref` is `todo!()`, so both harnesses must fail.
kani autoharness -Z autoharness --output-format=regular call_argument.rs
