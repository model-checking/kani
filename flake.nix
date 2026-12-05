# Copyright Kani Contributors
# SPDX-License-Identifier: Apache-2.0 OR MIT
{
  description = "Kani development shell";

  inputs = {
    charon = {
      type = "github";
      owner = "AeneasVerif";
      repo = "charon";
      # Keep this revision in sync with the charon submodule.
      rev = "e21fb23e3c936e3a8bcfc13c63d076bd539e4601";
      flake = false;
    };
    nixpkgs = {
      url = "github:NixOS/nixpkgs?ref=nixpkgs-unstable";
    };
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      charon,
      nixpkgs,
      rust-overlay,
    }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "aarch64-darwin"
      ];
      rust-toolchain-channel = (nixpkgs.lib.importTOML ./rust-toolchain.toml).toolchain.channel;
      manifest = (nixpkgs.lib.importTOML ./Cargo.toml).package;
      forAllSystems =
        f:
        nixpkgs.lib.genAttrs systems (
          system:
          f {
            pkgs = import nixpkgs {
              inherit system;
              overlays = [
                (import rust-overlay)
                (final: prev: {
                  cbmc = prev.cbmc.overrideAttrs (old: {
                    buildInputs = (old.buildInputs or [ ]) ++ [
                      final.minisat
                      final.zlib
                    ];
                    cmakeFlags = (builtins.filter (flag: !(final.lib.hasPrefix "-Dsat_impl=" flag)) old.cmakeFlags) ++ [
                      "-Dsat_impl=system-minisat2;cadical"
                    ];
                    postPatch =
                      (old.postPatch or "")
                      + final.lib.optionalString final.stdenv.hostPlatform.isDarwin ''
                        substituteInPlace src/libcprover-cpp/CMakeLists.txt \
                          --replace-fail '"[.]so$"' '"[.](so|dylib)$"'
                      '';
                  });
                })
              ];
            };
          }
        );
    in
    {
      packages = forAllSystems (
        { pkgs }:
        {
          kani = pkgs.callPackage (
            {
              lib,
              makeRustPlatform,
              rust-bin,
              makeWrapper,
              versionCheckHook,
              cbmc,
              kissat,
              cvc5,
              z3,
              zlib,
              stdenv,
              linkFarm,
              llbc ? false,
            }:
            let
              rustToolchain = rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
              platform = makeRustPlatform {
                cargo = rustToolchain;
                rustc = rustToolchain;
              };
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
              ];
              buildInputs = lib.optional stdenv.hostPlatform.isDarwin zlib;
              # Darwin strip removes the Rust metadata needed to compile verification harnesses.
              stripExclude = lib.optional stdenv.hostPlatform.isDarwin "*.rlib";
              env = {
                RUSTUP_TOOLCHAIN = rust-toolchain-channel;
                RUSTUP_HOME = linkFarm "kani-rustup-home" [
                  {
                    name = "toolchains/${rust-toolchain-channel}";
                    path = rustToolchain;
                  }
                ];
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
                  --replace-fail '"../charon/charon"' '"${charon}/charon"'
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
                  RUSTC_WRAPPER=${reproducible-build-rustc} cargo bundle ${lib.optionalString llbc "--llbc"} "$version"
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
                      lib.makeBinPath [
                        cbmc
                        kissat
                        cvc5
                        z3
                        rustToolchain
                      ]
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

                ${lib.optionalString llbc ''
                  for fixture in arith_checked enum; do
                    dir=$(mktemp -d "$TMPDIR/kani-llbc-$fixture.XXXXXX")
                    cp "tests/llbc/$fixture/test.rs" "$dir/test.rs"
                    (
                      cd "$dir"
                      kani -Zlean --print-llbc test.rs
                      test -s ./*.symtab.llbc
                    )
                  done
                ''}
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
            }
          ) { };
        }
      );
      checks = nixpkgs.lib.genAttrs systems (
        system:
        let
          inherit (self.packages.${system}) kani;
        in
        {
          inherit kani;
          kani-llbc = kani.override { llbc = true; };
        }
      );
      devShells = forAllSystems (
        { pkgs }:
        let
          rustToolchain = pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
          dev-shell-cargo = pkgs.writeShellScriptBin "cargo" ''
            if [[ "''${1-}" == "+${rust-toolchain-channel}" ]]; then
              shift
            fi
            exec ${rustToolchain}/bin/cargo "$@"
          '';
        in
        {
          default = pkgs.mkShell {
            packages = with pkgs; [
              dev-shell-cargo
              rustToolchain
              git
              git-lfs
              which
              (python3.withPackages (ps: [
                ps.cerberus
                ps.jinja2
                ps.pyyaml
              ]))
              jq
              time
              cbmc
              kissat
              cvc5
              z3
              mdbook
              mdbook-graphviz
              graphviz
            ];
            buildInputs = pkgs.lib.optional pkgs.stdenv.hostPlatform.isDarwin pkgs.zlib;
            shellHook = ''
              if [[ ! -d "''${HOME:-}" ]]; then
                export HOME="$PWD/.direnv/.home"
              fi
              export CARGO_HOME="''${CARGO_HOME:-$HOME/.cargo}"
              export PATH="$PATH:$CARGO_HOME/bin"
            '';
            env = {
              RUSTUP_TOOLCHAIN = rust-toolchain-channel;
              RUSTUP_HOME = pkgs.linkFarm "kani-rustup-home" [
                {
                  name = "toolchains/${rust-toolchain-channel}";
                  path = rustToolchain;
                }
              ];
            };
          };
        }
      );
    };
}
