#!/usr/bin/env bash
# Copyright Kani Contributors
# SPDX-License-Identifier: Apache-2.0 OR MIT

# Check whether a nightly toolchain comes before the fork of a Rust release from rust-lang/rust
# `main`, i.e. whether the nightly's commit is an ancestor of the release's beta branch.
#
# Usage: scripts/check_nightly_before_fork.sh <YYYY-MM-DD> [<release>]
#
# <release> is the release that forks, e.g. 1.102.0 (the default). The script needs `curl` and an
# authenticated GitHub CLI (`gh`).
#
# The answer is one of:
# - yes: the `beta` branch is on <release> and contains the nightly's commit.
# - no: the nightly's commit is already on a later version, or the `beta` branch is on <release>
#   and does not contain the commit.
# - inconclusive: the nightly was not published yet, or `beta` is not on <release> yet. Then the
#   script also reports what it knows from `main`, e.g. whether the version bump landed.
#
# Exit status: 0 for yes, 1 for no, 2 for inconclusive, 3 for errors (e.g. a failed `gh` call).

set -Eeuo pipefail
trap 'echo "error: line $LINENO failed" >&2; exit 3' ERR

if [[ $# -lt 1 || $# -gt 2 || ! "$1" =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}$ ]]; then
  echo "Usage: $0 <YYYY-MM-DD> [<release>]" >&2
  exit 3
fi
date=$1
release=${2:-1.102.0}
repo=rust-lang/rust

# The contents of `src/version` at a git ref of rust-lang/rust.
version_at() {
  local version
  version=$(gh api -H "Accept: application/vnd.github.raw+json" \
    "repos/$repo/contents/src/version?ref=$1" | tr -d '[:space:]')
  if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    echo "error: unexpected src/version at $1: $version" >&2
    exit 3
  fi
  echo "$version"
}

# Whether version $1 is later than version $2.
version_gt() {
  [[ "$1" != "$2" && "$(printf '%s\n%s\n' "$1" "$2" | sort -V | tail -n 1)" == "$1" ]]
}

hash_url="https://static.rust-lang.org/dist/$date/channel-rust-nightly-git-commit-hash.txt"
if ! commit=$(curl -sSf "$hash_url" 2> /dev/null); then
  echo "nightly-$date: inconclusive: it was not published ($hash_url)"
  exit 2
fi
commit=$(echo "$commit" | tr -d '[:space:]')
commit_version=$(version_at "$commit")
echo "nightly-$date: built from $repo@$commit (src/version $commit_version)"

if version_gt "$commit_version" "$release"; then
  echo "nightly-$date: no: it is already on $commit_version, after the $release fork"
  exit 1
fi

beta_version=$(version_at beta)
status=$(gh api "repos/$repo/compare/$commit...beta" --jq .status)
echo "beta: src/version $beta_version, compare $commit...beta: $status"

if [[ "$beta_version" == "$release" ]]; then
  case "$status" in
    ahead | identical)
      echo "nightly-$date: yes: the $release beta branch contains its commit"
      exit 0
      ;;
    *)
      echo "nightly-$date: no: the $release beta branch does not contain its commit"
      exit 1
      ;;
  esac
fi

# `beta` is not on $release yet. Report what `main` says.
main_version=$(version_at main)
echo "main: src/version $main_version"
if version_gt "$main_version" "$release"; then
  echo "nightly-$date: inconclusive: the version bump after the $release fork landed on main, and" \
    "the nightly's commit predates it, but beta was not promoted yet. Run this again after the" \
    "promotion."
else
  echo "nightly-$date: inconclusive: the version bump after the $release fork has not landed on" \
    "main yet."
fi
exit 2
