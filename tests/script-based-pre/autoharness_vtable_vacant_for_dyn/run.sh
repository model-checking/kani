#!/usr/bin/env bash
# Copyright Kani Contributors
# SPDX-License-Identifier: Apache-2.0 OR MIT

# A trait object of a trait with a `where (): HasAssoc<Assoc = Self>` bound used to crash the
# compiler while building its vtable (https://github.com/model-checking/kani/issues/5431).
kani autoharness -Z autoharness --output-format=regular vacant_for_dyn.rs
