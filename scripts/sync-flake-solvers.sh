#!/usr/bin/env bash
# Copyright Kani Contributors
# SPDX-License-Identifier: Apache-2.0 OR MIT

# Sync the solver source tags in flake.nix (and flake.lock) with kani-dependencies.
# Called by the solver update workflows before creating a PR, and can also be run
# manually after editing solver versions in kani-dependencies (e.g. KISSAT_VERSION).

set -euo pipefail

SCRIPT_DIR="$( cd "$( dirname "${BASH_SOURCE[0]}" )" >/dev/null 2>&1 && pwd )"
KANI_DIR="$(dirname "$SCRIPT_DIR")"
cd "$KANI_DIR"

source kani-dependencies

cbmc_ref="cbmc-${CBMC_VERSION}"
kissat_ref="rel-${KISSAT_VERSION}"
z3_ref="z3-${Z3_VERSION}"

sed -i.bak \
  -e '/cbmc-src = {/,/};/ s|\(ref[[:space:]]*=[[:space:]]*\)"[^"]*"|\1"'"$cbmc_ref"'"|' \
  -e '/kissat-src = {/,/};/ s|\(ref[[:space:]]*=[[:space:]]*\)"[^"]*"|\1"'"$kissat_ref"'"|' \
  -e '/z3-src = {/,/};/ s|\(ref[[:space:]]*=[[:space:]]*\)"[^"]*"|\1"'"$z3_ref"'"|' \
  flake.nix
rm -f flake.nix.bak

nix flake lock
