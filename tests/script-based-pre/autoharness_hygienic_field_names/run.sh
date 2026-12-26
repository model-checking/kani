#!/usr/bin/env bash
# Copyright Kani Contributors
# SPDX-License-Identifier: Apache-2.0 OR MIT

# A struct whose two fields are both named `field` after macro hygiene used to crash the compiler
# with "Components contain duplicates" (https://github.com/model-checking/kani/issues/5429).
kani autoharness -Z autoharness --output-format=regular hygienic_field_names.rs
