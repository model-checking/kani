#!/usr/bin/env bash
# Copyright Kani Contributors
# SPDX-License-Identifier: Apache-2.0 OR MIT

# This script is part of our CI nightly job to bump the toolchain version.
# It will potentially update the rust-toolchain.toml file, and run the
# regression.
#
# In order to manually run this script, you will need to do the following:
#
# 1. Set $GITHUB_ENV to point to an output file.
# 2. Install and configure GitHub CLI
#
# Kani moves from nightlies to Rust stable releases with Rust 1.102.0, in three steps:
#
# 1. Nightlies, one at a time, up to the cap (`nightly_cap` below): the last nightly before the
#    1.102 fork.
# 2. Then the dated betas of that release (`beta-YYYY-MM-DD`), one at a time, from the first one.
#    Dated betas are only published on some days.
# 3. When 1.102.0 ships, the stable upgrade workflow moves Kani to `channel = "1.102.0"`, and from
#    then on to each new stable release. This script then does nothing.
#
# A toolchain is only proposed if it ships `rustc-dev`, `llvm-tools`, `rustfmt` for all four bundle
# hosts and `rust-src` (see `rust_missing_components` in `rust_dist.sh`).

set -eu

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" > /dev/null 2>&1 && pwd)"
# shellcheck source=scripts/rust_dist.sh
source "${SCRIPT_DIR}/rust_dist.sh"

# The last nightly Kani may move to: the last nightly before the 1.102 fork. Manual upgrade PRs
# follow the same limit.
#
# nightly-2026-12-18 is built from rust-lang/rust `main` at 00:00 UTC on fork day, so it comes
# before the fork. Raise this to 2026-12-19 only if nightly-2026-12-19 also comes before the fork
# (check with `scripts/check_nightly_before_fork.sh 2026-12-19`).
#
# Set KANI_NIGHTLY_CAP to override it, e.g. to test this script.
nightly_cap=${KANI_NIGHTLY_CAP:-2026-12-18}

today=$(date -u +%Y-%m-%d)
current_channel=$(sed -n 's/^channel *= *"\(.*\)".*/\1/p' rust-toolchain.toml)

# Print `<channel> <commit>` for the first published `$1`-YYYY-MM-DD toolchain (`nightly` or
# `beta`) after date $2 and up to date $3, whose version is $4 and which has all the components
# Kani needs. Print nothing if there is none. Dates without a toolchain (HTTP 404) are skipped; any
# other download failure makes it fail, so that a transient error never skips a published
# toolchain.
first_toolchain_after() {
  local kind=$1 date=$2 last=$3 target=$4 manifest version hash missing status
  while [[ "$date" < "$last" ]]; do
    date=$(date --date "$date + 1 day" +%Y-%m-%d)
    status=0
    manifest=$(rust_manifest "$kind-$date") || status=$?
    if [[ $status -eq 2 ]]; then
      continue
    elif [[ $status -ne 0 ]]; then
      echo "error: could not read the manifest of $kind-$date" >&2
      return 1
    fi
    version=$(echo "$manifest" | rust_manifest_field pkg.rust version)
    version=${version%% *}
    version=${version%%-*}
    hash=$(echo "$manifest" | rust_manifest_field pkg.rust git_commit_hash)
    if [[ "$version" != "$target" ]]; then
      echo "Skip $kind-$date: it is $version, not $target" >&2
      continue
    fi
    missing=$(echo "$manifest" | rust_missing_components)
    if [[ -n "$missing" ]]; then
      echo "Skip $kind-$date: it lacks" $missing >&2
      continue
    fi
    echo "$kind-$date $hash"
    return
  done
}

# Stop the run (and fail the workflow step) if a manifest could not be read: retrying the next day
# is safer than skipping a toolchain or moving to the betas too early.
abort_update() {
  echo "error: $1; stopping without an upgrade" >&2
  exit 1
}

next=""
case "$current_channel" in
  nightly-????-??-??)
    info=$(rust_channel_info "$current_channel") || abort_update "no manifest for $current_channel"
    read -r current_version current_date current_hash <<< "$info"
    last=$nightly_cap
    if [[ "$today" < "$last" ]]; then
      last=$today
    fi
    next=$(first_toolchain_after nightly "$current_date" "$last" "$current_version") \
      || abort_update "a nightly manifest could not be read"
    if [[ -z "$next" && ! "$today" < "$nightly_cap" ]]; then
      # No nightly left before the cap: continue with the betas of the same release.
      next=$(first_toolchain_after beta "$nightly_cap" "$today" "$current_version") \
        || abort_update "a beta manifest could not be read"
    fi
    ;;
  beta-????-??-??)
    info=$(rust_channel_info "$current_channel") || abort_update "no manifest for $current_channel"
    read -r current_version current_date current_hash <<< "$info"
    next=$(first_toolchain_after beta "$current_date" "$today" "$current_version") \
      || abort_update "a beta manifest could not be read"
    ;;
  *)
    echo "Skip update: the toolchain is $current_channel, not a nightly or a beta"
    echo "next_step=none" >> "$GITHUB_ENV"
    # This script is sourced by the workflow: `return` stops it there, and `exit` if it is run.
    return 0 2> /dev/null || exit 0
    ;;
esac

echo "------ Start upgrade ------"
echo "- current: $current_channel ($current_version)"
echo "- next: ${next:-none}"
echo "- nightly cap: $nightly_cap"
echo "---------------------------"

if [[ -z "$next" ]]; then
  echo "Skip update: no newer toolchain for $current_version yet"
  echo "next_step=none" >> "$GITHUB_ENV"
  return 0 2> /dev/null || exit 0
fi

read -r next_channel next_hash <<< "$next"
# Upgrade branches are `toolchain-YYYY-MM-DD` for nightlies, as before, and
# `toolchain-beta-YYYY-MM-DD` for betas.
next_branch=toolchain-${next_channel#nightly-}
{
  echo "current_channel=$current_channel"
  echo "next_channel=$next_channel"
  echo "next_branch=$next_branch"
  echo "current_toolchain_hash=$current_hash"
  echo "next_toolchain_hash=$next_hash"
} >> "$GITHUB_ENV"

if gh issue list -S "\"Toolchain upgrade to $next_channel failed\"" --json number,title | grep title
then
  echo "Skip update: Found existing issue"
  echo "next_step=none" >> "$GITHUB_ENV"
elif ! git ls-remote --exit-code origin "$next_branch"
then
  echo "next_step=create_pr" >> "$GITHUB_ENV"

  # Modify rust-toolchain file
  sed -i "/^channel/ s/\"$current_channel\"/\"$next_channel\"/" rust-toolchain.toml

  git diff
  git clone --filter=tree:0 https://github.com/rust-lang/rust rust.git
  EOF=$(dd if=/dev/urandom bs=15 count=1 status=none | base64)
  {
    echo "git_log<<$EOF"
    # A beta is on its own branch, so the log from a nightly to a beta is not an ancestry path.
    if [[ "$next_channel" == nightly-* ]]; then
      git -C rust.git log --oneline --ancestry-path "$current_hash..$next_hash"
    else
      git -C rust.git log --oneline "$current_hash..$next_hash"
    fi | sed 's#^#https://github.com/rust-lang/rust/commit/#'
    echo "$EOF"
  } >> "$GITHUB_ENV"
  rm -rf rust.git

  # `kani-regression.sh` does not build the LLBC backend (and with it Charon), so a toolchain that
  # only breaks the LLBC backend would otherwise go unnoticed until the PR's LLBC job.
  if ! ./scripts/kani-regression.sh || ! ./scripts/kani-llbc-regression.sh ; then
    echo "next_step=create_issue" >> "$GITHUB_ENV"
  fi
else
  echo "Skip update: Found existing branch"
  echo "next_step=none" >> "$GITHUB_ENV"
fi
