#!/usr/bin/env bash
# Copyright Kani Contributors
# SPDX-License-Identifier: Apache-2.0 OR MIT

# A `TypeId` in a static used to crash the compiler with "not yet implemented"
# (https://github.com/model-checking/kani/issues/5430).
kani autoharness -Z autoharness --output-format=regular static_type_id.rs
