# Kani releases

This page explains when Kani releases, which Rust toolchain each release uses, and how a release is
made.

## When Kani releases

Kani releases twice a month, on the **1st and the 15th**. On those dates a workflow opens the
release PR. The release ships once a maintainer has reviewed it, usually within a few days.

Each release bumps the minor version: 0.70.0, 0.71.0, and so on. For an extra release, e.g. a
patch release with a fix that can't wait, a maintainer runs the same workflow by hand with the
version.

The releases planned around the move to Rust stable releases:

| Kani | Release PR opens | Rust toolchain |
|---|---|---|
| 0.69.0 | late December 2026, once `main` is on the 1.102 beta | a dated beta of Rust 1.102 |
| 0.70.0 | 2027-01-01 | a dated beta of Rust 1.102 |
| 0.71.0 | 2027-01-15 | a dated beta of Rust 1.102 |
| 0.72.0 | 2027-02-01 | a dated beta of Rust 1.102 |
| 0.73.0 | 2027-02-15 | Rust 1.102.0, the first stable release |

## Which Rust toolchain a release uses

Kani's compiler is built on the Rust compiler's internal crates. So each Kani release works with
exactly one Rust toolchain: the one in Kani's `rust-toolchain.toml`. `cargo kani setup` installs it
for you. Kani always uses its own toolchain to compile your crate, whatever toolchain your project
uses for normal builds.

From Rust 1.102.0 (released on 2027-02-04) on, that toolchain is **the latest Rust stable release,
pinned exactly**, for example `channel = "1.102.0"`:

- **Stable**, because the library code you verify (and the Rust standard library that
  [verify-rust-std](https://github.com/model-checking/verify-rust-std) verifies) then matches a
  release that everyone uses. Other tools can target the same release.
- **Exact**, because Kani links to the compiler's internals, which change in every release, even in
  patch releases. Kani pins `1.102.0` rather than `1.102`, which would float to the latest patch.
- Kani still needs some compiler features that are only available on nightly. It builds and runs
  with `RUSTC_BOOTSTRAP=1`, which enables them on a stable compiler. Kani sets it itself; you don't
  need to set it.

Until then, Kani uses nightlies, and from late December 2026 the dated betas of Rust 1.102
(`beta-YYYY-MM-DD`).

## How quickly Kani follows a new Rust release

Rust releases a new stable version every 6 weeks, and sometimes a patch release in between.

1. Kani prepares each release ahead of time, on a `rust-next` branch that follows Rust nightlies
   and then the release's beta. (Rust 1.102.0 is the exception: `main` itself is on the 1.102 beta
   and moves to 1.102.0 directly. `rust-next` supplies the `.0` upgrades from 1.103.0 on.)
2. Kani's `main` branch moves to a new stable release, or a patch release, **within 4 days** of its
   release.
3. The **next Kani release** on the 1st or 15th ships it. So a Kani release supports a new Rust
   release within about 2 weeks of it, and at most about 3 weeks.

## What this means for your crates

- Any crate that builds with the Rust stable release that Kani uses also builds with Kani.
- Language features and library APIs stabilized in a Rust release are available in Kani once Kani
  is on that release.
- Kani's compiler accepts `#![feature(...)]`, because it runs with `RUSTC_BOOTSTRAP=1`. But it only
  knows the unstable features of its own release. A crate that needs a nightly feature or API added
  after that release was branched from nightly won't build with Kani until Kani moves to a release
  that has it. Kani's compiler can be up to about 12 weeks older than the latest nightly.
- If your crate uses such a feature, you can hide that code from Kani with `#[cfg(not(kani))]`, or
  wait for the Kani release that has the feature.

## How a release is made

Everything is automated except the maintainer's review, the tag push and the publish.

1. **Release PR (automated).** On the 1st and 15th, the `Release PR` workflow
   (`.github/workflows/release-pr.yml`) runs `scripts/release_bump.sh` and opens "Bump Kani
   version to X.Y.Z" from the `release-X.Y.Z` branch. It bumps the version of every Kani crate,
   updates `Cargo.lock`, and adds a `## [X.Y.Z]` section to `CHANGELOG.md` that lists the PRs merged
   since the last release, without the routine ones (toolchain upgrades, cargo updates, dependabot
   and Charon bumps). PRs opened by workflows don't start CI by themselves, so the workflow starts
   it with `scripts/ci/start_pr_checks.sh`: the required checks, and the `Release Bundle` workflow,
   which builds and tests the bundles for all four hosts.
2. **Review (maintainer).** Check the `CHANGELOG.md` section: highlight breaking changes and drop
   entries that don't matter to users. Then merge the PR.
3. **Tag (maintainer).** Push the `kani-X.Y.Z` tag on the merge commit:

   ```bash
   git fetch origin main
   git tag kani-X.Y.Z <merge commit of the release PR>
   git push origin kani-X.Y.Z
   ```

4. **Draft release (automated).** The tag starts the `Release Bundle` workflow
   (`.github/workflows/release.yml`). It checks that the tag matches the crate version, builds and
   tests the bundles, and creates a **draft** GitHub release with the bundles and the
   `CHANGELOG.md` section as its notes. It also pushes the Docker image.
5. **Publish (maintainer).** Review the draft release and publish it.
6. **Crate (automated).** Publishing the release starts the `Publish crate` workflow
   (`.github/workflows/publish-crate.yml`), which publishes `kani-verifier` to crates.io.
   `cargo kani setup` downloads the bundle from the GitHub release, which is why the crate is
   published after the release.

Toolchain upgrades are automated too. Each one opens a PR that a maintainer reviews and merges:

- until Rust 1.102.0, the daily `Attempt toolchain update` workflow moves `main` to the next nightly
  up to the last one before the 1.102 branch, then to each dated 1.102 beta;
- the `Rust stable upgrade` workflow checks for new stable and patch releases every 3 hours, and
  opens "Upgrade toolchain to Rust 1.N.P";
- the `rust-next-upgrade` job moves the `rust-next` branch forward every day;
- the weekly `Attempt Charon update` job (Charon is used by the LLBC backend and follows Rust
  nightly) updates `main` while `main` is on a nightly, and `rust-next` once `main` is on a beta or
  a stable release. Charon upgrades then reach `main` with each stable upgrade from `rust-next`.

## If something fails

- **A bot PR has no checks.** The release PR and the toolchain, cargo, CBMC, Charon and Z3 update
  PRs start their CI with `scripts/ci/start_pr_checks.sh`. If that step failed, run
  `scripts/ci/start_pr_checks.sh <branch> <PR number>` yourself, or close and reopen the PR.
- **No release PR was opened.** Check the `Release PR` workflow run. It skips the PR if the
  `release-X.Y.Z` branch already exists. You can also run the workflow by hand, with an explicit
  `version`.
- **The tag doesn't match the crate version.** The release job fails. Delete the tag, fix the
  version on `main`, and tag again.
- **A bundle job fails.** Fix the problem on `main`, then move the tag before publishing anything:
  `git tag -f kani-X.Y.Z <commit>` and `git push -f origin kani-X.Y.Z`.
- **The crate was not published.** Check the `Publish crate` workflow run, fix the problem, and
  re-run it. As a last resort, run `cargo publish -p kani-verifier` from the tagged commit.
- **A tag pushed by automation didn't start the release.** Tags pushed with the default
  `GITHUB_TOKEN` don't trigger workflows. Run `gh workflow run release.yml --ref kani-X.Y.Z`.
