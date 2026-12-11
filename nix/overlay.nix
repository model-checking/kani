# Copyright Kani Contributors
# SPDX-License-Identifier: Apache-2.0 OR MIT

# Adds to nixpkgs:
#  * `kaniPackages`: the tools for this checkout, read from `rust-toolchain.toml` and
#    `kani-dependencies`;
#  * `kaniReleases.<version>` (and `kaniReleases.latest`): the same tools for each Kani release
#    recorded in `versions.json` by `nix run .#update-versions`, plus that release's `kani`.
# Requires rust-overlay to be applied first.
final: prev:
let
  inherit (final) lib;

  versions = lib.importJSON ./versions.json;

  # A version that was not recorded fails loudly instead of building the wrong version.
  source =
    name: version:
    versions.sources.${name}.${version}
      or (throw "kani: no source hash for ${name} ${version}; run `nix run .#update-versions`");

  # The tools Kani `version` needs. `toolchain` is the `[toolchain]` table of `rust-toolchain.toml`.
  # `bundles` maps Rust targets to the hashes of that release's bundles; only releases have them.
  mkKaniPackages =
    {
      bundles ? null,
      cbmcVersion,
      kissatVersion,
      toolchain,
      version,
    }:
    lib.makeScope final.newScope (self: {
      inherit version;

      toolchainChannel = toolchain.channel;

      rust-toolchain = final.rust-bin.fromRustupToolchain toolchain;

      rustup-shim = self.callPackage ./pkgs/rustup-shim.nix { };

      cbmc =
        let
          cbmcSource = source "cbmc" cbmcVersion;
          # The MiniSat 2 sources CBMC downloads at build time (CBMC checks the same MD5).
          srcminisat2 = final.fetchurl {
            url = "mirror://debian/pool/main/m/minisat2/minisat2_2.2.1.orig.tar.gz";
            hash = "sha256-5Ur6PBksF1O8gHXAx+Em1cSV2QZuP5CiWICRFJrJykA=";
          };
        in
        prev.cbmc.overrideAttrs (old: {
          version = cbmcVersion;
          src = final.fetchFromGitHub {
            owner = "diffblue";
            repo = "cbmc";
            tag = "cbmc-${cbmcVersion}";
            inherit (cbmcSource) hash;
          };
          # The CaDiCaL version this CBMC version downloads at build time.
          srccadical = final.fetchFromGitHub {
            owner = "arminbiere";
            repo = "cadical";
            tag = "rel-${cbmcSource.cadical}";
            hash = source "cadical" cbmcSource.cadical;
          };
          # nixpkgs' second patch points CBMC's CaDiCaL and glucose downloads at local sources, but
          # only matches the CaDiCaL version of nixpkgs' CBMC. Do the same for any version, and for
          # MiniSat 2.
          patches = lib.filter (
            p: !lib.hasSuffix "0002-Do-not-download-sources-in-cmake.patch" (toString p)
          ) old.patches;
          prePatch = (old.prePatch or "") + ''
            sed -i \
              -e 's|URL https://github.com/BrunoDutertre/glucose-syrup/archive/.*\.tar\.gz|SOURCE_DIR @srcglucose@|' \
              -e 's|URL https://github.com/arminbiere/cadical/archive/rel-.*\.tar\.gz|SOURCE_DIR @srccadical@|' \
              -e 's|URL http://ftp.debian.org/debian/pool/main/m/minisat2/minisat2_.*\.orig\.tar\.gz|SOURCE_DIR @srcminisat2@|' \
              -e '/SOURCE_DIR @src\(cadical\|glucose\|minisat2\)@/,/)/{/URL_\(MD5\|HASH\)/d}' \
              src/solvers/CMakeLists.txt
          '';
          postPatch = (old.postPatch or "") + ''
            mkdir -p srcminisat2
            tar -xzf ${srcminisat2} --strip-components=1 -C srcminisat2
            chmod -R u+w srcminisat2
            substituteInPlace src/solvers/CMakeLists.txt \
              --replace-fail "@srcminisat2@" "$PWD/srcminisat2"
          '';
          # Kani builds CBMC with both MiniSat 2 and CaDiCaL (`scripts/setup/*/install_cbmc.sh`), and
          # some of its tests select MiniSat with `#[kani::solver(minisat)]`. nixpkgs builds CaDiCaL
          # only.
          cmakeFlags = lib.filter (flag: !lib.hasPrefix "-Dsat_impl=" flag) old.cmakeFlags ++ [
            "-Dsat_impl=minisat2;cadical"
          ];
        });

      # Older releases do not use Kissat.
      kissat =
        if kissatVersion == null then
          null
        else
          prev.kissat.overrideAttrs (old: {
            version = kissatVersion;
            src = final.fetchFromGitHub {
              owner = "arminbiere";
              repo = "kissat";
              tag = "rel-${kissatVersion}";
              hash = source "kissat" kissatVersion;
            };
          });

      dev-shell = self.callPackage ./pkgs/dev-shell.nix { };
    }
    // lib.optionalAttrs (bundles != null) {
      kani = self.callPackage ./pkgs/kani-bin.nix { inherit bundles; };
    });

  dependencies = import ./lib/kani-dependencies.nix { inherit lib; } ../kani-dependencies;

  releases = lib.mapAttrs (
    version: release:
    mkKaniPackages {
      inherit version;
      inherit (release) bundles toolchain;
      cbmcVersion = release.cbmc;
      kissatVersion = release.kissat;
    }
  ) versions.releases;

  latest = lib.last (lib.sort lib.versionOlder (lib.attrNames releases));
in
{
  kaniPackages = mkKaniPackages {
    cbmcVersion = dependencies.CBMC_VERSION;
    kissatVersion = dependencies.KISSAT_VERSION or null;
    toolchain = (lib.importTOML ../rust-toolchain.toml).toolchain;
    version = (lib.importTOML ../Cargo.toml).package.version;
  };

  kaniReleases = releases // lib.optionalAttrs (releases != { }) { latest = releases.${latest}; };

  kani-update-versions = final.callPackage ./pkgs/update-versions.nix { };
}
