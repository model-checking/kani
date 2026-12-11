# Copyright Kani Contributors
# SPDX-License-Identifier: Apache-2.0 OR MIT

# Shell for building and testing Kani from a checkout (`cargo build-dev`,
# `./scripts/kani-regression.sh`, ...). It provides what `scripts/setup/` installs, pinned.
{
  cbmc,
  cvc5,
  git,
  jq,
  kissat,
  lib,
  libiconv,
  mkShell,
  python3,
  rust-toolchain,
  rustup-shim,
  stdenv,
  toolchainChannel,
  which,
  z3,
}:
mkShell {
  # `rustup-shim` must come before `rust-toolchain` so its `cargo` wins.
  packages = [
    rustup-shim
    rust-toolchain
    cbmc
    cvc5
    git
    jq
    # benchcomp (`tools/benchcomp`) and `scripts/gen_benchcomp_schemas.py`.
    (python3.withPackages (ps: [
      ps.cerberus
      ps.jinja2
      ps.pyyaml
    ]))
    which
    z3
  ]
  ++ lib.optional (kissat != null) kissat
  ++ lib.optional stdenv.hostPlatform.isDarwin libiconv;

  RUSTUP_HOME = "${rustup-shim}/rustup-home";
  RUSTUP_TOOLCHAIN = toolchainChannel;
}
