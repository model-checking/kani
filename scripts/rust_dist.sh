#!/usr/bin/env bash
# Copyright Kani Contributors
# SPDX-License-Identifier: Apache-2.0 OR MIT

# Helpers to read Rust channel manifests from static.rust-lang.org. Source this file.
#
# A channel is one of `nightly-YYYY-MM-DD`, `beta-YYYY-MM-DD`, `beta` (the latest beta) or an
# exact stable release `1.N.P`.

RUST_DIST=${RUST_DIST:-https://static.rust-lang.org/dist}

# The URL of the manifest of channel $1.
rust_manifest_url() {
  case "$1" in
    nightly-????-??-??) echo "$RUST_DIST/${1#nightly-}/channel-rust-nightly.toml" ;;
    beta-????-??-??) echo "$RUST_DIST/${1#beta-}/channel-rust-beta.toml" ;;
    beta) echo "$RUST_DIST/channel-rust-beta.toml" ;;
    stable) echo "$RUST_DIST/channel-rust-stable.toml" ;;
    [0-9]*.[0-9]*.[0-9]*) echo "$RUST_DIST/channel-rust-$1.toml" ;;
    *)
      echo "error: unsupported channel $1" >&2
      return 1
      ;;
  esac
}

# Print the manifest of channel $1. Return 2 if it was not published (HTTP 404), and 1 on any
# other failure (a timeout, a server error, ...), so that callers can tell an unpublished toolchain
# from a failed download. Transient failures are retried first.
rust_manifest() {
  local url file status
  url=$(rust_manifest_url "$1") || return 1
  file=$(mktemp)
  if ! status=$(curl --proto '=https' --tlsv1.2 -sS --retry 3 --output "$file" \
      --write-out '%{http_code}' "$url"); then
    rm -f "$file"
    echo "error: could not download $url" >&2
    return 1
  fi
  case "$status" in
    200) cat "$file" ;;
    404) ;;
    *) echo "error: $url returned HTTP $status" >&2 ;;
  esac
  rm -f "$file"
  case "$status" in
    200) return 0 ;;
    404) return 2 ;;
    *) return 1 ;;
  esac
}

# Print the value of key $2 in section $1 (e.g. `pkg.rust`, or `` for the top level) of the
# manifest on stdin.
rust_manifest_field() {
  awk -v section="$1" -v key="$2" '
    /^\[/ { current = substr($0, 2, length($0) - 2); next }
    current == section && $1 == key {
      sub(/^[^=]*= *"/, ""); sub(/"$/, ""); print; exit
    }'
}

# Print `<version> <date> <commit>` for channel $1, e.g. `1.103.0 2026-12-19 <hash>`, where the
# version has no pre-release suffix and the date is the manifest's. Fail if the channel was not
# published or its manifest could not be read.
rust_channel_info() {
  local manifest version date commit
  if ! manifest=$(rust_manifest "$1"); then
    echo "error: no manifest for $1" >&2
    return 1
  fi
  version=$(echo "$manifest" | rust_manifest_field pkg.rust version)
  date=$(echo "$manifest" | rust_manifest_field "" date)
  commit=$(echo "$manifest" | rust_manifest_field pkg.rust git_commit_hash)
  version=${version%% *}
  version=${version%%-*}
  if [[ -z "$version" || -z "$date" || -z "$commit" ]]; then
    echo "error: incomplete manifest for $1" >&2
    return 1
  fi
  echo "$version $date $commit"
}

# The minor version of release $1, e.g. 102 for 1.102.0.
rust_minor() {
  local minor=${1#*.}
  echo "${minor%%.*}"
}

# The hosts Kani ships release bundles for.
RUST_BUNDLE_HOSTS=(x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu x86_64-apple-darwin
  aarch64-apple-darwin)

# Print the components Kani needs that the manifest on stdin lacks for one of the bundle hosts,
# one `<component>/<host>` per line. Print nothing if it has them all.
rust_missing_components() {
  awk -v hosts="${RUST_BUNDLE_HOSTS[*]}" '
    BEGIN {
      split("rustc-dev llvm-tools-preview rustfmt-preview", pkgs, " ")
      split(hosts, hs, " ")
      for (p in pkgs) for (h in hs) need[pkgs[p] "/" hs[h]] = 1
      need["rust-src/*"] = 1
    }
    /^\[/ {
      current = ""
      if (match($0, /^\[pkg\.[^.]+\.target\./)) {
        pkg = substr($0, 6, RLENGTH - 13)
        target = substr($0, RLENGTH + 1, length($0) - RLENGTH - 1)
        gsub(/"/, "", target)
        current = pkg "/" target
      }
      next
    }
    current != "" && $1 == "available" && $3 == "true" { have[current] = 1 }
    END { for (n in need) if (!(n in have)) print n }' | sort
}
