// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! This module has all the logic to build Kani's sysroot folder.
//! In this folder, you can find the following folders:
//! - `bin/`: Where all Kani binaries will be located.
//! - `lib/`: Kani libraries as well as rust standard libraries.
//!
//! - `targets/<target-triplet>/lib/`: the `lib/` folder for another target, when one is
//!   requested with `--lib-target`. Each is a sysroot of its own.
//!
//! Rustc expects the sysroot to have a specific folder layout:
//! `{SYSROOT}/rustlib/<target-triplet>/lib/<libraries>`
//!
//! Kani's binaries always run on the host. Only the libraries are built for another target.

use crate::{AutoRun, cp};
use anyhow::{Result, bail, format_err};
use cargo_metadata::{Artifact, Message, TargetKind};
use std::ffi::OsStr;
use std::fs;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

macro_rules! path_buf {
    // The arguments are expressions that can be pushed to the PathBuf.
    ($base_path:expr, $($extra_path:expr),+) => {{
        let mut path_buf = PathBuf::from($base_path);
        $(path_buf.push($extra_path);)+
        path_buf
    }};
}

#[cfg(target_os = "linux")]
fn lib_extension() -> &'static str {
    "so"
}

#[cfg(target_os = "macos")]
fn lib_extension() -> &'static str {
    "dylib"
}

/// Returns the path to Kani sysroot. I.e.: folder where we store pre-compiled binaries and
/// libraries.
pub fn kani_sysroot() -> PathBuf {
    PathBuf::from(env!("KANI_SYSROOT"))
}

/// Returns the path to where Kani and std pre-compiled libraries are stored.
pub fn kani_sysroot_lib() -> PathBuf {
    path_buf!(kani_sysroot(), "lib")
}

/// Returns the path to where Kani libraries for concrete playback is kept.
pub fn kani_playback_lib() -> PathBuf {
    path_buf!(kani_sysroot(), "playback/lib")
}

/// Returns the path to where Kani libraries for no_core is kept.
pub fn kani_no_core_lib() -> PathBuf {
    path_buf!(kani_sysroot(), "no_core/lib")
}

/// Returns the path to where Kani and std pre-compiled libraries for `target` are stored, when
/// `target` is not the host.
pub fn kani_target_lib(target: &str) -> PathBuf {
    path_buf!(kani_sysroot(), "targets", target, "lib")
}

/// The targets that already have a folder under `targets/`, from an earlier
/// `cargo build-dev --lib-target`, sorted so the build order is stable.
pub fn existing_lib_targets() -> Result<Vec<String>> {
    let targets = path_buf!(kani_sysroot(), "targets");
    if !targets.is_dir() {
        return Ok(vec![]);
    }
    let mut found = vec![];
    for entry in fs::read_dir(targets)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            found.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    found.sort();
    Ok(found)
}

/// Returns the path to where Kani's pre-compiled binaries are stored.
fn kani_sysroot_bin() -> PathBuf {
    path_buf!(kani_sysroot(), "bin")
}

/// Returns the host target, which Kani's own libraries are built for unless asked otherwise.
fn host_target() -> &'static str {
    env!("TARGET")
}

/// Build the `lib/` folder and `lib-playback/` for the new sysroot.
/// - The `lib/` folder contains the sysroot for verification.
/// - The `lib-playback/` folder contains the sysroot used for playback.
pub fn build_lib(bin_folder: &Path) -> Result<()> {
    let compiler_path = bin_folder.join("kani-compiler");
    build_no_core_lib(&compiler_path)?;
    build_verification_lib(&compiler_path)?;
    build_playback_lib(&compiler_path)
}

/// Build the `lib/` folder for the new sysroot used during verification.
/// This will include Kani's libraries as well as the standard libraries compiled with --emit-mir.
fn build_verification_lib(compiler_path: &Path) -> Result<()> {
    build_verification_lib_for(compiler_path, host_target(), &kani_sysroot_lib())
}

/// Build the verification `lib/` folder for a target other than the host, in
/// `targets/<target>/lib/`. Only verification needs it: concrete playback runs on the host, and
/// `verify-std` uses the host's `no_core` library.
pub fn build_target_lib(bin_folder: &Path, target: &str) -> Result<()> {
    if target == host_target() {
        // The host's libraries are already in `lib/`.
        return Ok(());
    }
    let compiler_path = bin_folder.join("kani-compiler");
    build_verification_lib_for(&compiler_path, target, &kani_target_lib(target))
}

fn build_verification_lib_for(
    compiler_path: &Path,
    target: &str,
    sysroot_lib: &Path,
) -> Result<()> {
    let extra_args =
        ["-Z", "build-std=panic_abort,std,test", "--config", "profile.dev.panic=\"abort\""];
    let compiler_args = ["--kani-compiler", "-Cllvm-args=--ignore-global-asm --build-std"];
    let packages = ["std", "kani", "kani_macros"];
    let artifacts = build_kani_lib(compiler_path, target, &packages, &extra_args, &compiler_args)?;
    copy_artifacts(&artifacts, sysroot_lib, Some(target))
}

/// Build the `lib-playback/` folder that will be used during counter example playback.
/// This will include Kani's libraries compiled with `concrete-playback` feature enabled.
fn build_playback_lib(compiler_path: &Path) -> Result<()> {
    let extra_args =
        ["--features=std/concrete_playback,kani/concrete_playback", "-Z", "build-std=std,test"];
    let packages = ["std", "kani", "kani_macros"];
    let artifacts = build_kani_lib(compiler_path, host_target(), &packages, &extra_args, &[])?;
    copy_artifacts(&artifacts, &kani_playback_lib(), Some(host_target()))
}

/// Build the no core library folder that will be used during std verification.
fn build_no_core_lib(compiler_path: &Path) -> Result<()> {
    let extra_args = ["--features=kani_macros/no_core", "--features=kani_core/no_core"];
    let packages = ["kani_core", "kani_macros"];
    let artifacts = build_kani_lib(compiler_path, host_target(), &packages, &extra_args, &[])?;
    copy_artifacts(&artifacts, &kani_no_core_lib(), None)
}

fn build_kani_lib(
    compiler_path: &Path,
    target: &str,
    packages: &[&str],
    extra_cargo_args: &[&str],
    extra_rustc_args: &[&str],
) -> Result<Vec<Artifact>> {
    // Run cargo build with -Z build-std
    let target_dir = env!("KANI_BUILD_LIBS");
    let args = [
        "build",
        "-Z",
        "unstable-options",
        "--target-dir",
        target_dir,
        "-Z",
        "target-applies-to-host",
        "-Z",
        "host-config",
        "--profile",
        "dev",
        // Disable debug assertions for now as a mitigation for
        // https://github.com/model-checking/kani/issues/1740
        "--config",
        "profile.dev.debug-assertions=false",
        // `nightly_diagnostics` makes `proc-macro2-diagnostics` (used by `kani_macros`) report
        // errors through `proc_macro::Diagnostic`. Its build script only sets it on a nightly
        // channel. Without it, on a stable toolchain, the macros expand errors to
        // `::core::compile_error!`, which drops their notes and does not resolve in a Rust 2015
        // crate. `RUSTC_BOOTSTRAP` allows the feature it needs.
        "--config",
        "host.rustflags=[\"--cfg=kani\", \"--cfg=kani_sysroot\", \"--cfg=nightly_diagnostics\"]",
        "--target",
        target,
        "--message-format",
        "json-diagnostic-rendered-ansi",
    ];
    let mut rustc_args = vec![
        "--cfg=kani",
        "--cfg=kani_sysroot",
        "-Z",
        "always-encode-mir",
        "-Z",
        "mir-enable-passes=-RemoveStorageMarkers",
        // Kani copies these rlibs into its sysroot and later compiles against them on their own,
        // so they must carry full metadata. Without this the rlib holds only a metadata stub and
        // the full `.rmeta` is left behind in the build directory, which fails as
        // "only metadata stub found for `rlib` dependency".
        "-Z",
        "embed-metadata=yes",
    ];
    rustc_args.extend_from_slice(extra_rustc_args);
    let mut cmd = Command::new("cargo")
        .env("CARGO_ENCODED_RUSTFLAGS", rustc_args.join("\x1f"))
        .env("RUSTC", compiler_path)
        .args(args)
        .args(packages.iter().copied().flat_map(|pkg| ["-p", pkg]))
        .args(extra_cargo_args)
        .stdout(Stdio::piped())
        .spawn()
        .expect("Failed to run `cargo build`.");

    // Collect the build artifacts.
    let artifacts = build_artifacts(&mut cmd);
    let exit_status = cmd.wait().expect("Couldn't get cargo's exit status");
    // `exit_ok` is an experimental API where we could do `.exit_ok().expect("...")` instead of the
    // below use of `panic`.
    if !exit_status.success() {
        bail!("Build failed: `cargo build-dev` didn't complete successfully");
    }

    // Create sysroot folder hierarchy.
    Ok(artifacts)
}

/// Copy all the artifacts to their correct place to generate a valid sysroot.
/// With `std_target`, the standard libraries are also copied, into the folder rustc expects for
/// that target.
fn copy_artifacts(
    artifacts: &[Artifact],
    sysroot_lib: &Path,
    std_target: Option<&str>,
) -> Result<()> {
    // Create sysroot folder.
    sysroot_lib.exists().then(|| fs::remove_dir_all(sysroot_lib));
    fs::create_dir_all(sysroot_lib)?;

    //  Copy Kani libraries into sysroot top folder.
    copy_libs(artifacts, sysroot_lib, &is_kani_lib);
    // The driver links Kani's libraries by name (e.g. `--extern std=<sysroot>/lib/libstd.rlib`).
    // Cargo used to report an unhashed copy of each package it was asked to build, but as of
    // nightly-2026-11-11 it reports only the hashed file in `deps/` (e.g. `libstd-<hash>.rlib`),
    // so give every Kani rlib its unhashed name as well.
    copy_unhashed_kani_rlibs(artifacts, sysroot_lib)?;

    //  Copy standard libraries into rustlib/<target>/lib/ folder.
    if let Some(target) = std_target {
        let std_path = path_buf!(&sysroot_lib, "rustlib", target, "lib");
        fs::create_dir_all(&std_path).unwrap_or_else(|_| panic!("Failed to create {std_path:?}"));
        copy_libs(artifacts, &std_path, &is_std_lib);
    }
    Ok(())
}

/// Check if an artifact is a rust library that can be used by rustc on further crates compilations.
/// This inspects the kind of targets that this artifact originates from.
fn is_rust_lib(artifact: &Artifact) -> bool {
    artifact.target.kind.iter().any(|kind| match kind {
        TargetKind::Lib | TargetKind::RLib | TargetKind::ProcMacro => true,
        TargetKind::Bin
        | TargetKind::DyLib
        | TargetKind::CDyLib
        | TargetKind::StaticLib
        | TargetKind::CustomBuild => false,
        _ => unreachable!("Unknown crate type {kind}"),
    })
}

/// Return whether this a kani library.
/// For a given artifact, check if this is a library or proc_macro, and whether this is a local
/// crate, i.e., that it is part of the Kani repository.
fn is_kani_lib(artifact: &Artifact) -> bool {
    is_rust_lib(artifact) && artifact.target.src_path.starts_with(env!("KANI_REPO_ROOT"))
}

/// Is this a std library or one of its dependencies.
/// For a given artifact, check if this is a library or proc_macro, and whether its source does
/// not belong to a Kani library.
fn is_std_lib(artifact: &Artifact) -> bool {
    is_rust_lib(artifact) && !is_kani_lib(artifact)
}

/// Copy the library files from the artifacts that match the given `predicate`.
/// This function will iterate over the list of artifacts generated by the compiler, it will
/// filter the artifacts according to the given predicate. For the artifacts that satisfy the
/// predicate, it will copy the following files to the `target` folder.
///  - `rlib`: Store metadata for future codegen and executable code for concrete executions.
///  - shared library which are used for proc_macros.
fn copy_libs<P>(artifacts: &[Artifact], target: &Path, mut predicate: P)
where
    P: FnMut(&Artifact) -> bool,
{
    assert!(target.is_dir(), "Expected a folder, but found {}", target.display());
    for artifact in artifacts.iter().filter(|&x| predicate(x)).cloned() {
        artifact
            .filenames
            .iter()
            .filter(|path| {
                path.extension() == Some("rlib") || path.extension() == Some(lib_extension())
            })
            .for_each(|lib| cp(lib.clone().as_std_path(), target).unwrap());
    }
}

/// Rename the rlib of each Kani library in `target` to `lib<crate>.rlib`, if Cargo reported it
/// under a hashed name. Renaming rather than copying keeps one file per crate in the library
/// search path, so rustc never finds two candidates for the same crate. rustc identifies a crate
/// by its metadata, not its file name.
fn copy_unhashed_kani_rlibs(artifacts: &[Artifact], target: &Path) -> Result<()> {
    for artifact in artifacts.iter().filter(|&x| is_kani_lib(x)) {
        let unhashed = format!("lib{}.rlib", artifact.target.name.replace('-', "_"));
        for rlib in artifact.filenames.iter().filter(|path| path.extension() == Some("rlib")) {
            let Some(name) = rlib.file_name() else { continue };
            if name != unhashed {
                fs::rename(target.join(name), target.join(&unhashed))?;
            }
        }
    }
    Ok(())
}

/// Collect all the artifacts generated by Cargo build.
/// This will also include libraries that didn't need to be rebuild.
fn build_artifacts(cargo_cmd: &mut Child) -> Vec<Artifact> {
    let reader = BufReader::new(cargo_cmd.stdout.take().unwrap());
    Message::parse_stream(reader)
        .filter_map(|message| {
            match message.unwrap() {
                Message::CompilerMessage(msg) => {
                    // Print message as cargo would.
                    println!("{msg}");
                    None
                }
                Message::CompilerArtifact(artifact) => Some(artifact),
                Message::BuildScriptExecuted(_) | Message::BuildFinished(_) => {
                    // do nothing
                    None
                }
                // Non-exhaustive enum.
                _ => None,
            }
        })
        .collect()
}

/// Build Kani binaries with the extra arguments provided and return the path to the binaries folder.
/// Extra arguments to be given to `cargo build` while building Kani's binaries.
/// Note that the following arguments are always provided:
/// ```bash
/// cargo build --bins -Z unstable-options --artifact-dir $KANI_SYSROOT/bin/
/// ```
pub fn build_bin<T: AsRef<OsStr>>(extra_args: &[T]) -> Result<PathBuf> {
    let out_dir = kani_sysroot_bin();
    let args = ["--bins", "-Z", "unstable-options", "--artifact-dir", out_dir.to_str().unwrap()];
    Command::new("cargo")
        .arg("build")
        .args(extra_args)
        .args(args)
        .run()
        .or(Err(format_err!("Failed to build binaries.")))?;
    Ok(out_dir)
}

/// Build tool binaries with the extra arguments provided.
/// At present, the only tool we build for the bundle is `kani-cov`, but this
/// could include other tools in the future.
pub fn build_tools<T: AsRef<OsStr>>(extra_args: &[T]) -> Result<()> {
    let args = ["-p", "kani-cov"];
    Command::new("cargo")
        .arg("build")
        .args(extra_args)
        .args(args)
        .run()
        .or(Err(format_err!("Failed to build tool binaries.")))?;
    Ok(())
}
