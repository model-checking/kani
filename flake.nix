# Copyright Kani Contributors
# SPDX-License-Identifier: Apache-2.0 OR MIT
rec {
  description = "Kani development shell";

  inputs = {
    nixpkgs = {
      url = "github:NixOS/nixpkgs?ref=nixpkgs-unstable";
    };
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    flake-utils = {
      url = "github:numtide/flake-utils";
    };
    charon-src = {
      type = "github";
      owner = "AeneasVerif";
      repo = "charon";
      # Keep this revision in sync with the charon submodule.
      rev = "01d8875fd599a2a38f56fb96fed6880b8492fb09";
      flake = false;
    };
    # Solver refs are synced with kani-dependencies by scripts/sync-flake-solvers.sh.
    cbmc-src = {
      type = "github";
      owner = "diffblue";
      repo = "cbmc";
      ref = "cbmc-6.11.0";
      flake = false;
    };
    kissat-src = {
      type = "github";
      owner = "arminbiere";
      repo = "kissat";
      ref = "rel-4.0.1";
      flake = false;
    };
    z3-src = {
      type = "github";
      owner = "Z3Prover";
      repo = "z3";
      ref = "z3-5.5.0";
      flake = false;
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      rust-overlay,
      flake-utils,
      charon-src,
      cbmc-src,
      kissat-src,
      z3-src,
    }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "aarch64-darwin"
      ];
      inherit (nixpkgs) lib;
      rustToolchainChannel = (lib.importTOML ./rust-toolchain.toml).toolchain.channel;
      manifest = (lib.importTOML ./Cargo.toml).package;
      tagVersion =
        prefix: tag:
        assert lib.hasPrefix prefix tag;
        lib.removePrefix prefix tag;
    in
    flake-utils.lib.eachSystem systems (
      system:
      let
        pkgs = import nixpkgs {
          inherit system;
          overlays = [
            (import rust-overlay)
          ];
        };

        cbmc = pkgs.cbmc.overrideAttrs (old: {
          version = tagVersion "cbmc-" inputs."cbmc-src".ref;
          src = cbmc-src;
          buildInputs = (old.buildInputs or [ ]) ++ [
            pkgs.minisat
            pkgs.zlib
          ];
          cmakeFlags = (builtins.filter (flag: !(lib.hasPrefix "-Dsat_impl=" flag)) old.cmakeFlags) ++ [
            "-Dsat_impl=system-minisat2;cadical"
          ];
          postPatch =
            (old.postPatch or "")
            + lib.optionalString pkgs.stdenv.hostPlatform.isDarwin ''
              substituteInPlace src/libcprover-cpp/CMakeLists.txt \
                  --replace-fail '"[.]so$"' '"[.](so|dylib)$"'
            '';
        });

        kissat = pkgs.kissat.overrideAttrs (old: {
          version = tagVersion "rel-" inputs."kissat-src".ref;
          src = kissat-src;
        });

        z3 = pkgs.z3.overrideAttrs (old: {
          version = tagVersion "z3-" inputs."z3-src".ref;
          src = z3-src;
        });

        rustToolchain = pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
        rustupHome = pkgs.linkFarm "kani-rustup-home" [
          {
            name = "toolchains/${rustToolchainChannel}";
            path = rustToolchain;
          }
        ];
        platform = pkgs.makeRustPlatform {
          cargo = rustToolchain;
          rustc = rustToolchain;
        };
        # Kani's link step invokes `goto-cc` on library/kani/kani_lib.c, and `goto-cc` compiles
        # C sources with `gcc` by default. Darwin's stdenv provides `cc`/`clang` but not `gcc`,
        # so expose `cc` under the `gcc` name for Kani builds and runs.
        gcc-shim = pkgs.runCommand "gcc-shim" { } ''
          mkdir -p $out/bin
          ln -s ${pkgs.stdenv.cc}/bin/cc $out/bin/gcc
        '';
        kani =
          let
            inherit (pkgs)
              makeWrapper
              versionCheckHook
              cvc5
              zlib
              stdenv
              ;
          in
          platform.buildRustPackage {
            pname = "kani";
            inherit (manifest) version;
            src = ./.;
            cargoLock = {
              lockFile = ./Cargo.lock;
              outputHashes."tracing-tree-0.4.0" = "19l82ayb3jdnx446ppb4zhq98g4db4qzbb7wqqcb2s7zx6q1ffb2";
            };
            nativeBuildInputs = [
              cbmc
              kissat
              makeWrapper
            ]
            ++ lib.optional stdenv.hostPlatform.isDarwin gcc-shim;
            buildInputs = lib.optional stdenv.hostPlatform.isDarwin zlib;
            # Darwin strip removes the Rust metadata needed to compile verification harnesses.
            stripExclude = lib.optional stdenv.hostPlatform.isDarwin "*.rlib";
            env = {
              RUSTUP_TOOLCHAIN = rustToolchainChannel;
              RUSTUP_HOME = rustupHome;
              CARGO_INCREMENTAL = "0";
            }
            // lib.optionalAttrs stdenv.hostPlatform.isDarwin {
              ZERO_AR_DATE = "1";
            };
            prePatch = ''
              for dep in ${rustToolchain}/lib/rustlib/src/rust/library/vendor/*; do
                test -e "$cargoDepsCopy/''${dep##*/}" || ln -s "$dep" "$cargoDepsCopy/"
              done
            '';
            postPatch = ''
              substituteInPlace kani-compiler/Cargo.toml \
                --replace-fail '"../charon/charon"' '"${charon-src}/charon"'
            '';
            buildPhase =
              let
                reproducible-build-rustc = pkgs.writeShellScript "reproducible-build-rustc" ''
                  exec "$@" "--remap-path-prefix=$NIX_BUILD_TOP=/build" ${
                    # ld64's debug map must not depend on the build directory when it computes LC_UUID.
                    lib.optionalString stdenv.hostPlatform.isDarwin
                      ''-Zosx-rpath-install-name=yes -Clink-arg=-Wl,-oso_prefix,"$NIX_BUILD_TOP/"''
                  }
                '';
              in
              ''
                runHook preBuild
                RUSTC_WRAPPER=${reproducible-build-rustc} cargo bundle "$version"
                runHook postBuild
              '';
            doCheck = true;
            installPhase = ''
              runHook preInstall
              root="$out/lib/kani/kani-$version"
              mkdir -p "$out/bin" "$root"
              tar -xzf kani-"$version"-*.tar.gz --strip-components=1 -C "$root"
              ln -s ${rustToolchain} "$root/toolchain"
              for name in kani cargo-kani; do
                makeWrapper "$root/bin/kani-driver" "$out/bin/$name" --argv0 "$name" \
                  --prefix PATH : ${
                    lib.makeBinPath (
                      [
                        cbmc
                        kissat
                        cvc5
                        z3
                        rustToolchain
                      ]
                      ++ lib.optional stdenv.hostPlatform.isDarwin gcc-shim
                    )
                  } \
                  --suffix PATH : ${lib.makeBinPath [ stdenv.cc ]}
              done
              runHook postInstall
            '';
            doInstallCheck = true;
            nativeInstallCheckInputs = [ versionCheckHook ];
            installCheckPhase = ''
              runHook preInstallCheck
              export PATH="$out/bin:$PATH"
              cp -R tests/cargo-kani/simple-lib "$TMPDIR/kani-install-check"

              cd "$TMPDIR/kani-install-check"
              kani src/lib.rs --harness test_sum
              cargo kani --harness test_sum
              cargo-kani --harness test_sum
              cd -

              runHook postInstallCheck
            '';
            meta = {
              inherit (manifest) description;
              homepage = manifest.repository;
              changelog = "${manifest.repository}/blob/kani-${manifest.version}/CHANGELOG.md";
              license = with lib.licenses; [
                mit
                asl20
              ];
              platforms = systems;
              mainProgram = "kani";
            };
          };
      in
      {
        packages = {
          inherit kani;
        };
        checks =
          let
            # kani-dependencies uses KEY="value" lines and # comments, which parse as TOML.
            deps = lib.importTOML ./kani-dependencies;
          in
          {
            cbmc-version = pkgs.testers.testVersion {
              package = cbmc;
              version = deps.CBMC_VERSION;
            };
            inherit kani;
            kissat-version = pkgs.testers.testVersion {
              package = kissat;
              version = deps.KISSAT_VERSION;
            };
            z3-version = pkgs.testers.testVersion {
              package = z3;
              version = deps.Z3_VERSION;
            };
          };
        devShells =
          let
            dev-shell-cargo = pkgs.writeShellScriptBin "cargo" ''
              if [[ "''${1-}" == "+${rustToolchainChannel}" ]]; then
                shift
              fi
              exec ${rustToolchain}/bin/cargo "$@"
            '';
          in
          {
            default = pkgs.mkShell {
              packages = [
                dev-shell-cargo
                rustToolchain
                pkgs.git
                pkgs.git-lfs
                pkgs.which
                (pkgs.python3.withPackages (ps: [
                  ps.cerberus
                  ps.jinja2
                  ps.pyyaml
                ]))
                pkgs.jq
                pkgs.time
                cbmc
                kissat
                pkgs.cvc5
                z3
                pkgs.mdbook
                pkgs.mdbook-graphviz
                pkgs.graphviz
              ]
              ++ lib.optional pkgs.stdenv.hostPlatform.isDarwin gcc-shim;

              buildInputs = lib.optional pkgs.stdenv.hostPlatform.isDarwin pkgs.zlib;
              shellHook = ''
                if [[ ! -d "''${HOME:-}" ]]; then
                  export HOME="$PWD/.local/.home"
                fi
                export CARGO_HOME="''${CARGO_HOME:-$HOME/.cargo}"
                export PATH="$PATH:$CARGO_HOME/bin"
              '';
              env = {
                RUSTUP_TOOLCHAIN = rustToolchainChannel;
                RUSTUP_HOME = rustupHome;
              };
            };
          };
        formatter = pkgs.nixfmt;
      }
    );
}
