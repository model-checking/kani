#!/usr/bin/env bash
# Copyright Kani Contributors
# SPDX-License-Identifier: Apache-2.0 OR MIT

# A derived `Debug` impl whose where clause can never hold used to crash the compiler with
# "Failed to resolve `std::fmt::Debug::fmt`" (https://github.com/model-checking/kani/issues/5432).
# Functions with such bounds must be skipped, while `ok_fn` in the same crate is still verified.
kani autoharness -Z autoharness --output-format=regular trivial_bounds.rs
