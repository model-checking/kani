#!/usr/bin/env bash
# Copyright Kani Contributors
# SPDX-License-Identifier: Apache-2.0 OR MIT

# This script is part of our CI nightly job to bump the Charon pin (the `charon` submodule, used by
# the LLBC backend) to Charon's latest `nightly-*` tag. It updates the submodule and `Cargo.lock`,
# checks that Kani repeats Charon's `[patch.crates-io]` entries (see `check_charon_patches`), runs
# the LLBC regression, and tells the workflow what to do next via `$GITHUB_ENV`:
#
# - `next_step=create_pr`: the bump passed `kani-llbc-regression.sh`; open a PR;
# - `next_step=create_issue`: it failed and no failure issue is open; file one. When the patch
#   check failed, `failure_details` says which entries to add or update;
# - `next_step=comment_issue`: it failed and the failure issue (`failure_issue`) is open; add a
#   comment for the new tag instead of filing another issue;
# - `next_step=none`: nothing to do (already at the latest tag, the PR branch exists, or the open
#   failure issue already mentions this tag).
#
# Charon tags nearly every day, so failures are tracked in a single rolling issue rather than one
# per tag.

set -eu

# The one-line `[patch.crates-io]` entries (`name = { git = "...", ... }`) of the manifest `$1`.
patch_entries() {
  awk '/^\[/ { in_patch = ($0 == "[patch.crates-io]") } in_patch && /^[A-Za-z0-9_-]+ *=/' "$1"
}

# The value of the key `$1` (e.g. `git` or `rev`) in the inline table `$2`, whatever the spacing.
git_value() {
  echo "$2" | sed -nE "s/.*(^|[{,[:space:]])$1[[:space:]]*=[[:space:]]*\"([^\"]+)\".*/\\2/p"
}

# Cargo only applies the `[patch]` section of the root workspace, so inside Kani's workspace a crate
# that Charon patches comes from crates.io unless Kani's `Cargo.toml` repeats the patch. Print each
# of Charon's patches that Kani lacks or has with another git URL or revision than the one Charon's
# `Cargo.lock` pins, with the entry to use.
check_charon_patches() {
  local line name entry url rev expected kani_entry kani_url kani_rev
  patch_entries charon/charon/Cargo.toml | while IFS= read -r line; do
    # Split at the first `=`: the name may be followed by spaces or directly by `=`.
    name=${line%%=*}
    name=${name//[[:space:]]/}
    entry=${line#*=}
    # Patches of crates that Kani does not build (e.g. for Charon's optional features) don't matter.
    grep -qxF "name = \"$name\"" Cargo.lock || continue
    url=$(git_value git "$entry")
    # The commit in the crate's `source = "git+<url>[?<ref>]#<commit>"` in Charon's lock file.
    rev=$(awk -v name="name = \"$name\"" '$0 == "[[package]]" { found = 0 } $0 == name { found = 1 }
      found && /^source = "git\+/ { sub(/.*#/, ""); sub(/"$/, ""); print; exit }' \
      charon/charon/Cargo.lock)
    expected="$name = { git = \"$url\", rev = \"$rev\" }"
    kani_entry=$(patch_entries Cargo.toml | grep -E "^$name *=" || true)
    # Compare the values, not the formatting of the entry.
    kani_url=$(git_value git "$kani_entry")
    kani_rev=$(git_value rev "$kani_entry")
    if [ -z "$url" ] || [ -z "$rev" ]; then
      echo "- \`$name\`: not a git patch that \`charon/charon/Cargo.lock\` pins; check it by hand"
    elif [ -z "$kani_entry" ]; then
      echo "- \`$name\` is missing: add \`$expected\`"
    elif [ "$kani_url" != "$url" ] || [ "$kani_rev" != "$rev" ]; then
      echo "- \`$name\` is stale (\`$kani_entry\`): use \`$expected\`"
    fi
  done
}

failure_title="Automatic Charon upgrade failed"
charon_url=$(git config -f .gitmodules submodule.charon.url)

current_commit=$(git ls-tree HEAD charon | awk '{print $3}')
# Only accept tags of the expected shape: the name ends up in branch names, titles and commands.
next_tag=$(git ls-remote --tags --refs "$charon_url" 'nightly-*' | sed 's#.*refs/tags/##' | \
  grep -E '^nightly-[0-9]{4}\.[0-9]{2}\.[0-9]{2}$' | sort | tail -1)
if [ -z "$next_tag" ]; then
  echo "No nightly-YYYY.MM.DD tag found at $charon_url"
  exit 1
fi
# Fetch the tag with enough history to relate it to the current pin.
git -C charon fetch --quiet --filter=tree:0 "$charon_url" "refs/tags/$next_tag:refs/tags/$next_tag"
next_commit=$(git -C charon rev-parse "$next_tag^{commit}")
current_tag=$(git -C charon describe --tags --exact-match "$current_commit" 2>/dev/null || true)
current_name=${current_tag:-${current_commit:0:10}}
{
  echo "current_charon=$current_name"
  echo "current_charon_commit=$current_commit"
  echo "next_charon=$next_tag"
  echo "next_charon_commit=$next_commit"
} >> "$GITHUB_ENV"

echo "------ Start upgrade ------"
echo "- current: $current_name ($current_commit)"
echo "- next: $next_tag ($next_commit)"
echo "---------------------------"

failure_issue=$(gh issue list --state open --search "\"$failure_title\" in:title" \
  --json number,title --jq ".[] | select(.title == \"$failure_title\") | .number" | head -1)
echo "failure_issue=$failure_issue" >> "$GITHUB_ENV"

if [ "$next_commit" = "$current_commit" ]; then
  echo "Skip update: already at $next_tag"
  echo "next_step=none" >> "$GITHUB_ENV"
  exit 0
fi
if git ls-remote --exit-code origin "charon-$next_tag" > /dev/null; then
  echo "Skip update: found existing branch charon-$next_tag"
  echo "next_step=none" >> "$GITHUB_ENV"
  exit 0
fi
if [ -n "$failure_issue" ] && \
    gh issue view "$failure_issue" --json body,comments --jq '.body, .comments[].body' | \
      grep -qF "$next_tag"; then
  echo "Skip update: issue #$failure_issue already reports $next_tag"
  echo "next_step=none" >> "$GITHUB_ENV"
  exit 0
fi

# The (first-parent, i.e. merged-PR) log of the update, for the PR or issue, capped so that the
# text stays well below GitHub's size limit for issue and PR bodies.
max_log=200
log=$(git -C charon log --oneline --first-parent "$current_commit..$next_commit")
count=$(echo "$log" | wc -l)
EOF=$(dd if=/dev/urandom bs=15 count=1 status=none | base64)
{
  echo "charon_log<<$EOF"
  echo "Full comparison: https://github.com/AeneasVerif/charon/compare/$current_commit...$next_commit"
  echo
  echo "$log" | head -n "$max_log" | \
    sed 's#^\([0-9a-f]*\) #https://github.com/AeneasVerif/charon/commit/\1 #'
  if [ "$count" -gt "$max_log" ]; then
    echo "... and $((count - max_log)) more"
  fi
  echo "$EOF"
} >> "$GITHUB_ENV"

git -C charon checkout --quiet "$next_commit"
cargo update -p charon
git diff --stat

patch_problems=$(check_charon_patches)
if [ -n "$patch_problems" ]; then
  echo "Kani's [patch.crates-io] does not match Charon's:"
  echo "$patch_problems"
  {
    echo "failure_details<<$EOF"
    echo "Kani's \`Cargo.toml\` must repeat Charon's \`[patch.crates-io]\` entries for the crates that"
    echo "Kani builds (Cargo only applies the root workspace's patches), at the revision that"
    echo "\`charon/charon/Cargo.lock\` pins. Fix these entries, and allow any new git source in"
    echo "\`deny.toml\`:"
    echo
    echo "$patch_problems"
    echo "$EOF"
  } >> "$GITHUB_ENV"
fi

# With wrong patches, Charon would be built against the wrong crates: skip the regression.
if [ -z "$patch_problems" ] && ./scripts/kani-llbc-regression.sh; then
  echo "next_step=create_pr" >> "$GITHUB_ENV"
elif [ -n "$failure_issue" ]; then
  echo "next_step=comment_issue" >> "$GITHUB_ENV"
else
  echo "next_step=create_issue" >> "$GITHUB_ENV"
fi
