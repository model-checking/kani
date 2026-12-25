#!/usr/bin/env bash
# Copyright Kani Contributors
# SPDX-License-Identifier: Apache-2.0 OR MIT

# Prepare a Kani release: bump the version and add a CHANGELOG.md section. See RELEASE.md.
#
# Usage: scripts/release_bump.sh [<new-version>]
#
# Without <new-version>, the minor version goes up by one (e.g. 0.68.0 -> 0.69.0). The script
# updates the `version` of every crate that has Kani's version, refreshes Cargo.lock, and adds a
# `## [<new-version>]` section to CHANGELOG.md with the PRs merged since the last release, as
# GitHub's generated release notes list them. Routine PRs (toolchain upgrades, cargo updates,
# dependabot and Charon bumps) are left out, as in earlier entries. Review the section before
# merging.
#
# Needs `cargo` and an authenticated GitHub CLI (`gh`) with read access to the repository.
# Set KANI_REPO to use another repository for the release notes (default: model-checking/kani).

set -eu

repo=${KANI_REPO:-model-checking/kani}
old=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
if [[ $# -ge 1 ]]; then
  new=$1
else
  IFS=. read -r major minor _ <<< "$old"
  new="$major.$((minor + 1)).0"
fi
if [[ ! "$new" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "error: invalid version $new" >&2
  exit 1
fi
echo "Bump Kani from $old to $new"

# 1. Crate versions. All of Kani's own crates share its version.
git grep -l "^version = \"$old\"$" -- '*Cargo.toml' ':!tests' ':!charon' | while read -r file; do
  sed -i "s/^version = \"$old\"$/version = \"$new\"/" "$file"
  echo "- $file"
done

# 2. Cargo.lock, for the workspace crates only.
cargo update --workspace --quiet

# 3. CHANGELOG.md.
notes=$(gh api "repos/$repo/releases/generate-notes" -f tag_name="kani-$new" \
  -f target_commitish=main -f previous_tag_name="kani-$old" --jq .body)
routine='^\* (Automatic (toolchain upgrade|cargo update|upgrade of)|Upgrade (the )?Rust toolchain to|Update toolchain to|Upgrade Charon|Bump .* from )'
section=$(
  echo "## [$new]"
  echo
  echo "$notes" | grep -Ev "$routine" | grep -Ev ' by @(dependabot|github-actions)' |
    sed 's/^## /### /'
  echo
)
section="$section" awk '!done && /^## \[/ { print ENVIRON["section"] "\n"; done = 1 } { print }' \
  CHANGELOG.md > CHANGELOG.md.new
mv CHANGELOG.md.new CHANGELOG.md
echo "Added the $new section to CHANGELOG.md"
