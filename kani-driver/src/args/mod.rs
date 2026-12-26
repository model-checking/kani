// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
//! Module that define Kani's command line interface. This includes all subcommands.

pub mod autoharness_args;
pub mod cargo;
pub mod common;
pub mod list_args;
pub mod playback_args;
pub mod std_args;

use self::common::*;
use crate::args::cargo::CargoTargetArgs;
use crate::util::warning;
use cargo::CargoCommonArgs;
use clap::builder::{PossibleValue, TypedValueParser};
use clap::{ValueEnum, error::ContextKind, error::ContextValue, error::Error, error::ErrorKind};
use kani_metadata::{CbmcSolver, SUPPORTED_TARGETS, supported_targets_list};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;
use strum::VariantNames;

/// Trait used to perform extra validation after parsing.
pub trait ValidateArgs {
    /// Perform post-parsing validation but do not abort.
    fn validate(&self) -> Result<(), Error>;
}

/// Validate a set of arguments and ensure they are in a valid state.
/// This method will abort execution with a user friendly error message if the state is invalid.
pub fn check_is_valid<T>(command: &T)
where
    T: clap::Parser + ValidateArgs,
{
    command
        .validate()
        .or_else(|e| -> Result<(), ()> { e.format(&mut T::command()).exit() })
        .unwrap()
}

#[allow(dead_code)]
pub fn print_obsolete(verbosity: &CommonArgs, option: &str) {
    if !verbosity.quiet {
        warning(&format!(
            "The `{option}` option is obsolete. This option no longer has any effect and should be removed"
        ))
    }
}

#[allow(dead_code)]
pub fn print_deprecated(verbosity: &CommonArgs, option: &str, version: &str, alternative: &str) {
    if !verbosity.quiet {
        warning(&format!(
            "The `{option}` option has been deprecated since {version} and will be removed soon. \
            Consider {alternative} instead"
        ))
    }
}

/// First step in two-phase stabilization.
/// When an unstable option is first stabilized, print this warning that `-Z unstable-options` has no effect.
/// This warning should last for one release only; in the next Kani release, remove it.
pub fn print_stabilized_option_warning(verbosity: &CommonArgs, option: &str, version: &str) {
    if !verbosity.quiet {
        warning(&format!(
            "The `--{option}` option has been stable since {version} and no longer requires {} to enable. \
            Remove it unless it is needed for another unstable option.",
            UnstableFeature::UnstableOptions.as_argument_string(),
        ))
    }
}

/// First step in two-phase stabilization.
/// When an unstable feature is first stabilized, print this warning that `-Z {feature}` has no effect.
/// This warning should last for one release only; in the next Kani release, remove it.
pub fn print_stabilized_feature_warning(
    verbosity: &CommonArgs,
    feature: UnstableFeature,
    version: &str,
) {
    if !verbosity.quiet {
        warning(&format!(
            "The `{feature}` feature has been stable since {version} and no longer requires {} to enable",
            feature.as_argument_string()
        ))
    }
}

// By default we configure CBMC to use 16 bits to represent the object bits in pointers.
const DEFAULT_OBJECT_BITS: u32 = 16;

/// The target triple Kani itself was built for, which is the default verification target
/// (see build.rs).
pub const HOST_TARGET: &str = env!("TARGET");

#[derive(Clone, Copy, Debug, PartialEq, Eq, strum_macros::EnumString)]
enum TimeUnit {
    #[strum(serialize = "s")]
    Seconds,
    #[strum(serialize = "m")]
    Minutes,
    #[strum(serialize = "h")]
    Hours,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timeout {
    value: u32,
    unit: TimeUnit,
}

impl FromStr for Timeout {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let last_char = s.chars().last().unwrap();
        let (value_str, unit_str) = if last_char.is_ascii_digit() {
            // no suffix
            (s, "s")
        } else {
            s.split_at(s.len() - 1)
        };
        let value = value_str.parse::<u32>().map_err(|_| "Invalid timeout value")?;

        let unit = TimeUnit::from_str(unit_str).map_err(
            |_| "Invalid time unit. Use 's' for seconds, 'm' for minutes, or 'h' for hours",
        )?;

        Ok(Timeout { value, unit })
    }
}

impl From<Timeout> for Duration {
    fn from(timeout: Timeout) -> Self {
        match timeout.unit {
            TimeUnit::Seconds => Duration::from_secs(timeout.value as u64),
            TimeUnit::Minutes => Duration::from_secs(timeout.value as u64 * 60),
            TimeUnit::Hours => Duration::from_secs(timeout.value as u64 * 3600),
        }
    }
}

#[derive(Debug, clap::Parser)]
#[command(
    name = "kani",
    about = "Verify a single Rust crate. For more information, see https://github.com/model-checking/kani",
    args_override_self = true,
    subcommand_negates_reqs = true,
    subcommand_precedence_over_arg = true,
    args_conflicts_with_subcommands = true,
    disable_version_flag = true
)]
pub struct StandaloneArgs {
    /// Rust file to verify
    #[arg(required_unless_present = "version")]
    pub input: Option<PathBuf>,

    #[command(flatten)]
    pub verify_opts: VerificationArgs,

    #[command(subcommand)]
    pub command: Option<StandaloneSubcommand>,

    #[arg(long, hide = true)]
    pub crate_name: Option<String>,

    /// Print version information
    #[arg(long, short = 'V')]
    pub version: bool,
}

/// Kani takes optional subcommands to request specialized behavior.
/// When no subcommand is provided, there is an implied verification subcommand.
#[derive(Debug, clap::Subcommand)]
pub enum StandaloneSubcommand {
    /// Create and run harnesses automatically for eligible functions. Implies -Z function-contracts and -Z loop-contracts.
    Autoharness(Box<autoharness_args::StandaloneAutoharnessArgs>),
    /// List contracts and harnesses.
    List(Box<list_args::StandaloneListArgs>),
    /// Execute concrete playback testcases of a local crate.
    Playback(Box<playback_args::KaniPlaybackArgs>),
    /// Verify the rust standard library.
    ///
    /// The build of the standard library is reused while its inputs (the library sources, the Kani
    /// compiler and its libraries, the arguments and `RUSTFLAGS`) are unchanged. Delete the
    /// `kani_verify_std` folder in the target directory to force a rebuild.
    VerifyStd(Box<std_args::VerifyStdArgs>),
}

#[derive(Debug, clap::Parser)]
#[command(
    name = "cargo-kani",
    about = "Verify a Rust crate. For more information, see https://github.com/model-checking/kani",
    args_override_self = true,
    disable_version_flag = true
)]
pub struct CargoKaniArgs {
    #[command(subcommand)]
    pub command: Option<CargoKaniSubcommand>,

    #[command(flatten)]
    pub verify_opts: VerificationArgs,

    /// Print version information
    #[arg(long, short = 'V')]
    pub version: bool,
}

/// cargo-kani takes optional subcommands to request specialized behavior
#[derive(Debug, clap::Subcommand)]
pub enum CargoKaniSubcommand {
    /// Create and run harnesses automatically for eligible functions. Implies -Z function-contracts and -Z loop-contracts.
    /// See https://model-checking.github.io/kani/reference/experimental/autoharness.html for documentation.
    Autoharness(Box<autoharness_args::CargoAutoharnessArgs>),

    /// List contracts and harnesses.
    List(Box<list_args::CargoListArgs>),

    /// Execute concrete playback testcases of a local package.
    Playback(Box<playback_args::CargoPlaybackArgs>),
}

// Common arguments for invoking Kani for verification purpose. This gets put into KaniContext,
// whereas anything above is "local" to "main"'s control flow.
// When adding an argument to this struct, make sure that it's in alphabetical order as displayed to the user when running --help.
#[derive(Debug, clap::Args)]
#[clap(next_help_heading = "Verification Options")]
pub struct VerificationArgs {
    /// Link external C files referenced by Rust code.
    /// This is an experimental feature and requires `-Z c-ffi` to be used
    #[arg(long, hide = true, num_args(1..))]
    pub c_lib: Vec<PathBuf>,

    /// Pass through directly to CBMC; must be the last flag.
    /// This feature is unstable and it requires `-Z unstable-options` to be used
    #[arg(
        long,
        allow_hyphen_values = true,
        num_args(0..)
    )]
    // consumes everything
    pub cbmc_args: Vec<OsString>,

    /// Generate concrete playback unit test.
    /// If value supplied is 'print', Kani prints the unit test to stdout.
    /// If value supplied is 'inplace', Kani automatically adds the unit test to your source code.
    /// This option does not work with `--output-format old`.
    #[arg(long, ignore_case = true, value_enum)]
    pub concrete_playback: Option<ConcretePlaybackMode>,

    /// Enable Kani coverage output alongside verification result
    #[arg(long, hide_short_help = true)]
    pub coverage: bool,

    /// Specify the value used for loop unwinding in CBMC
    #[arg(long)]
    pub default_unwind: Option<u32>,

    /// Output the verification results to a JSON file at the specified path.
    /// This feature is unstable and it requires `-Z export-json` to be used
    #[arg(long)]
    pub export_json: Option<PathBuf>,

    /// When specified, the harness filter will only match the exact fully qualified name of a harness
    #[arg(long, requires("harnesses"))]
    pub exact: bool,

    /// Enable extra pointer checks such as invalid pointers in relation operations and pointer
    /// arithmetic overflow.
    /// This feature is unstable and it may yield false counter examples. It requires
    /// `-Z unstable-options` to be used
    #[arg(long, hide_short_help = true)]
    pub extra_pointer_checks: bool,

    /// Stop the verification process as soon as one of the harnesses fails.
    /// Harnesses already running when that happens still finish and are counted, so under
    /// `--jobs N` the set of reported harnesses depends on how many were in flight.
    #[arg(long)]
    pub fail_fast: bool,

    /// Force Kani to rebuild all packages before the verification.
    #[arg(long)]
    pub force_build: bool,

    /// Generate C file equivalent to inputted program for debug purpose.
    /// This feature is unstable, and it requires `-Z unstable-options` to be used
    #[arg(long, hide_short_help = true)]
    pub gen_c: bool,

    /// If specified, only run harnesses that match this filter. This option can be provided
    /// multiple times, which will run all tests matching any of the filters.
    /// If used with --exact, the harness filter will only match the exact fully qualified name of a harness.
    #[arg(long = "harness", num_args(1), value_name = "HARNESS_FILTER")]
    pub harnesses: Vec<String>,

    /// Timeout for each harness with optional suffix ('s': seconds, 'm': minutes, 'h': hours). Default is seconds. This option is experimental and requires `-Z unstable-options` to be used.
    #[arg(long)]
    pub harness_timeout: Option<Timeout>,

    /// Do not error out for crates containing `global_asm!`.
    /// This option may impact the soundness of the analysis and may cause false proofs and/or counterexamples
    #[arg(long, hide_short_help = true)]
    pub ignore_global_asm: bool,

    /// Do not replace `assert!`, `panic!`, and related macros with Kani's versions.
    /// Assertion failures are then reported as generic panics, without the original condition
    /// or message. Use this as an escape hatch if your crate's macro imports conflict with
    /// Kani's injected overrides (error E0659: `assert` is ambiguous).
    #[arg(long, hide_short_help = true)]
    pub no_assert_overrides: bool,

    /// Number of threads to spawn to verify harnesses in parallel.
    /// Omit the flag entirely to run sequentially (i.e. one thread).
    /// Pass -j to run with the thread pool's default number of threads.
    /// Pass -j <N> to specify N threads.
    #[arg(short, long, hide_short_help = true)]
    jobs: Option<Option<usize>>,

    /// Keep temporary files generated throughout Kani process. This is already the default
    /// behavior for `cargo-kani`.
    #[arg(long, hide_short_help = true)]
    pub keep_temps: bool,

    /// Do not assert the function contracts of dependencies. Requires -Z function-contracts.
    #[arg(long, hide_short_help = true)]
    pub no_assert_contracts: bool,

    /// Turn off assertion reachability checks
    #[arg(long)]
    pub no_assertion_reach_checks: bool,

    /// Run Kani without codegen. Useful for quick feedback on whether the code would compile successfully (similar to `cargo check`).
    /// This feature is unstable and requires `-Z unstable-options` to be used
    #[arg(long, hide_short_help = true)]
    pub no_codegen: bool,

    /// Disable restricting the targets of virtual table function pointer calls
    #[arg(long, hide_short_help = true)]
    pub no_restrict_vtable: bool,

    /// Disable CBMC's slice formula which prevents values from being assigned to redundant variables in traces.
    #[arg(long, hide_short_help = true)]
    pub no_slice_formula: bool,

    /// Kani will only compile the crate. No verification will be performed
    #[arg(long, hide_short_help = true)]
    pub only_codegen: bool,

    /// Write each harness's goto binary, instrumented as for verification, to
    /// `<binary>.instrumented.out` and stop before running CBMC. The binary does not carry the
    /// options Kani would pass to CBMC, such as `--unwind`.
    #[arg(long, hide_short_help = true)]
    pub only_instrument: bool,

    /// Toggle between different styles of output. Defaults to "regular", except for
    /// `autoharness`, which defaults to "terse" (to support parallel harness verification,
    /// c.f. `--jobs`) unless this option is passed explicitly.
    #[arg(long, ignore_case = true, value_enum)]
    pub output_format: Option<OutputFormat>,

    /// Write verification results into per-harness files, rather than to stdout
    #[arg(long, hide_short_help = true)]
    pub output_into_files: bool,

    /// Write verbose and terse log output to the specified file.
    /// When enabled with an interactive terminal, progress indicator will be shown on terminal
    /// while detailed logs are written to the file.
    #[arg(long, value_name = "PATH")]
    pub log_file: Option<PathBuf>,

    /// Print final LLBC for Lean backend. This requires the `-Z lean` option.
    #[arg(long, hide = true)]
    pub print_llbc: bool,

    /// Compute verification results under the assumption that no panic occurs.
    /// This feature is unstable, and it requires `-Z unstable-options` to be used
    #[arg(long, hide_short_help = true)]
    pub prove_safety_only: bool,

    /// Randomize the layout of structures. This option can help catching code that relies on
    /// a specific layout chosen by the compiler that is not guaranteed to be stable in the future.
    /// If a value is given, it will be used as the seed for randomization
    /// See the `-Z randomize-layout` and `-Z layout-seed` arguments of the rust compiler.
    #[arg(long)]
    pub randomize_layout: Option<Option<u64>>,

    /// Restrict the targets of virtual table function pointer calls.
    /// This feature is unstable and it requires `-Z restrict-vtable` to be used
    #[arg(long, hide = true, conflicts_with = "no_restrict_vtable")]
    pub restrict_vtable: bool,

    /// Execute CBMC's sanity checks to ensure the goto-program we generate is correct.
    #[arg(long, hide_short_help = true)]
    pub run_sanity_checks: bool,

    /// Write SARIF output (Static Analysis Results Interchange Format) to the given path.
    #[arg(long, value_name = "PATH")]
    pub sarif: Option<PathBuf>,

    /// Specify the CBMC solver to use. Overrides the harness `solver` attribute.
    /// If no solver is specified (with --solver or harness attribute), Kani will use CaDiCaL.
    #[arg(long, value_parser = CbmcSolverValueParser::new(CbmcSolver::VARIANTS))]
    pub solver: Option<CbmcSolver>,

    /// Synthesize loop contracts for all loops.
    #[arg(
        long,
        hide_short_help = true,
        conflicts_with("unwind"),
        conflicts_with("default_unwind")
    )]
    pub synthesize_loop_contracts: bool,

    /// Directory for all generated artifacts.
    #[arg(long)]
    pub target_dir: Option<PathBuf>,

    /// Verify for this target triple instead of the host's, e.g. `riscv64gc-unknown-linux-gnu`.
    /// Kani's libraries must have been built for it, see `cargo build-dev --lib-target`.
    /// This option is experimental and requires `-Z unstable-options` to be used.
    #[arg(long = "target", value_name = "TRIPLE")]
    pub target_triple: Option<String>,

    /// Enable test function verification. Only use this option when the entry point is a test function
    #[arg(long)]
    pub tests: bool,

    /// Specify the value used for loop unwinding for the specified harness in CBMC
    #[arg(long, requires("harnesses"))]
    pub unwind: Option<u32>,

    /// Write the GotoC symbol table to a file in JSON format instead of goto binary format.
    #[arg(long, hide = true)]
    pub write_json_symtab: bool,

    #[command(flatten)]
    pub checks: CheckArgs,

    #[command(flatten)]
    pub common_args: CommonArgs,

    /// Arguments to pass down to Cargo
    #[command(flatten)]
    pub cargo: CargoCommonArgs,

    /// Arguments used to select Cargo target.
    #[command(flatten)]
    pub target: CargoTargetArgs,
}

#[derive(PartialEq, Debug, Clone, Copy)]
pub enum NumThreads {
    /// The user specified a specific number of threads to use (the `-j [COUNT]` option).
    UserSpecified(usize),
    /// The user asked for multithreading, but didn't specify exactly how much (the `-j` option).
    ThreadPoolDefault,
    /// The user didn't ask for any multithreading (default).
    NoMultithreading,
}

impl NumThreads {
    /// Build a Rayon thread pool with this job count.
    pub(crate) fn build_thread_pool(
        self,
    ) -> Result<rayon::ThreadPool, rayon::ThreadPoolBuildError> {
        let mut builder = rayon::ThreadPoolBuilder::new();
        match self {
            Self::UserSpecified(num_threads) => {
                builder = builder.num_threads(num_threads);
            }
            Self::NoMultithreading => {
                builder = builder.num_threads(1);
            }
            Self::ThreadPoolDefault => {
                // Rayon uses its default number of threads.
            }
        }
        builder.build()
    }

    /// Checks if this will spawn multiple threads in the pool.
    pub fn will_multithread(&self) -> bool {
        match self {
            Self::UserSpecified(x) if *x != 1 => true,
            Self::ThreadPoolDefault => true,
            _ => false,
        }
    }
}

impl VerificationArgs {
    /// Whether the LLBC backend (`-Z lean`) replaces the CBMC one. It writes no goto program, so
    /// there is nothing to link or verify: Kani stops once the compiler has run.
    pub fn uses_llbc_backend(&self) -> bool {
        self.common_args.unstable_features.contains(UnstableFeature::Lean)
    }

    /// The target triple to verify for: the one given with `--target`, otherwise the host's.
    pub fn verification_target(&self) -> &str {
        self.target_triple.as_deref().unwrap_or(HOST_TARGET)
    }

    /// Whether `--target` names a platform other than the host's.
    pub fn is_cross_target(&self) -> bool {
        self.verification_target() != HOST_TARGET
    }

    pub fn restrict_vtable(&self) -> bool {
        self.common_args.unstable_features.contains(UnstableFeature::RestrictVtable)
            && !self.no_restrict_vtable
    }

    /// Assertion reachability checks should be disabled
    pub fn assertion_reach_checks(&self) -> bool {
        !self.no_assertion_reach_checks
    }

    /// Suppress our default value, if the user has supplied it explicitly in --cbmc-args
    pub fn cbmc_object_bits(&self) -> Option<u32> {
        if self.cbmc_args.contains(&OsString::from("--object-bits")) {
            None
        } else {
            Some(DEFAULT_OBJECT_BITS)
        }
    }

    /// Given the string representation of an option, warn if it's enabled while
    /// UnstableFeature::UnstableOptions is also enabled.
    /// This is for cases where the option was previously unstable but has since been stabilized.
    /// Example invocation: self.check_unnecessary_unstable_option(self.jobs.is_some(), "jobs");
    #[allow(dead_code)]
    pub fn check_unnecessary_unstable_option(&self, enabled: bool, option: &str) {
        // Note that the body of this function is subject to change; an option
        // will only be here if it has been stabilized *recently*, such that we should still warn about unstable-options.
        // So a body of just `None` is fine, since that just means that no unstable options are currently in that in-between period.
        // Example of an appropriate body:
        // ```rust
        //    match option {
        //      "jobs" => Some("0.63.0".to_string()),
        //      _ => None,
        //    }
        // ```
        // for the unstable jobs option, which was stabilized in version 0.63.
        #[allow(clippy::match_single_binding)]
        fn stabilization_version(option: &str) -> Option<String> {
            match option {
                _ => None,
            }
        }
        let stabilization_version = stabilization_version(option);
        if let Some(version) = stabilization_version
            && enabled
            && self.common_args.unstable_features.contains(UnstableFeature::UnstableOptions)
        {
            print_stabilized_option_warning(&self.common_args, option, &version)
        }
    }

    /// The output format, defaulting to `regular` when the user did not specify one.
    pub fn output_format(&self) -> OutputFormat {
        self.output_format.unwrap_or(OutputFormat::Regular)
    }

    /// Default to parallel harness verification with terse output for `autoharness`, which
    /// typically generates hundreds of harnesses; sequential verification is a poor fit.
    ///
    /// Explicit user choices are preserved: `--output-format` is only defaulted when the user
    /// did not pass it, and `--jobs` is only defaulted when the user did not pass it *and* the
    /// resulting format is `terse` (parallel verification requires terse output, c.f.
    /// `validate`). Consequently `--output-format=regular` (or `old`) opts back into sequential
    /// verification, while a bare `--jobs=N` still gets the terse output it needs.
    ///
    /// This must run *before* argument validation, so that validation sees the options the run
    /// will actually use; it is idempotent, so calling it again later is harmless.
    pub fn apply_autoharness_parallel_defaults(&mut self) {
        if self.output_format.is_none() {
            self.output_format = Some(OutputFormat::Terse);
        }
        if self.jobs.is_none() && self.output_format() == OutputFormat::Terse {
            self.jobs = Some(None); // `-j`: the thread pool's default thread count
        }
    }

    /// Computes how many threads should be used to verify harnesses.
    pub fn jobs(&self) -> NumThreads {
        match self.jobs {
            None => NumThreads::NoMultithreading, // no argument, default 1
            Some(None) => NumThreads::ThreadPoolDefault, // -j
            Some(Some(x)) => NumThreads::UserSpecified(x), // -j=x
        }
    }

    /// Are experimental function contracts enabled?
    pub fn is_function_contracts_enabled(&self) -> bool {
        self.common_args.unstable_features.contains(UnstableFeature::FunctionContracts)
    }

    /// Is experimental stubbing enabled?
    pub fn is_stubbing_enabled(&self) -> bool {
        self.common_args.unstable_features.contains(UnstableFeature::Stubbing)
            || self.is_function_contracts_enabled()
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
pub enum ConcretePlaybackMode {
    Print,
    // Otherwise clap will default to `in-place`
    #[value(name = "inplace")]
    InPlace,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum OutputFormat {
    Regular,
    Terse,
    Old,
}

#[derive(Debug, clap::Args)]
#[clap(next_help_heading = "Memory Checks")]
pub struct CheckArgs {
    /// Turn off all default checks
    #[arg(long)]
    pub no_default_checks: bool,

    /// Turn off default memory safety checks
    #[arg(long)]
    pub no_memory_safety_checks: bool,

    /// Turn off default overflow checks
    #[arg(long)]
    pub no_overflow_checks: bool,

    /// Turn off undefined function checks
    #[arg(long)]
    pub no_undefined_function_checks: bool,

    /// Turn off default unwinding checks
    #[arg(long)]
    pub no_unwinding_checks: bool,
}

impl CheckArgs {
    pub fn memory_safety_on(&self) -> bool {
        !self.no_default_checks && !self.no_memory_safety_checks
    }
    pub fn overflow_on(&self) -> bool {
        !self.no_default_checks && !self.no_overflow_checks
    }
    pub fn undefined_function_on(&self) -> bool {
        !self.no_default_checks && !self.no_undefined_function_checks
    }
    pub fn unwinding_on(&self) -> bool {
        !self.no_default_checks && !self.no_unwinding_checks
    }
}

/// Utility function to error out on arguments that are invalid Cargo specific.
///
/// We currently define a bunch of cargo specific arguments as part of the overall arguments,
/// however, they are invalid in the Kani standalone usage. Explicitly check them for now.
/// TODO: Remove this as part of <https://github.com/model-checking/kani/issues/1831>
fn check_no_cargo_opt(is_set: bool, name: &str) -> Result<(), Error> {
    if is_set {
        Err(Error::raw(
            ErrorKind::UnknownArgument,
            format!("argument `{name}` cannot be used with standalone Kani."),
        ))
    } else {
        Ok(())
    }
}

impl ValidateArgs for StandaloneArgs {
    fn validate(&self) -> Result<(), Error> {
        self.verify_opts.validate()?;

        match &self.command {
            Some(StandaloneSubcommand::VerifyStd(args)) => args.validate()?,
            Some(StandaloneSubcommand::List(args)) => args.validate()?,
            Some(StandaloneSubcommand::Autoharness(args)) => args.validate()?,
            // TODO: Invoke PlaybackArgs::validate()
            None | Some(StandaloneSubcommand::Playback(..)) => {}
        };

        // Cargo target arguments.
        check_no_cargo_opt(self.verify_opts.target.bins, "--bins")?;
        check_no_cargo_opt(self.verify_opts.target.lib, "--lib")?;
        check_no_cargo_opt(!self.verify_opts.target.bin.is_empty(), "--bin")?;
        // Cargo common arguments.
        check_no_cargo_opt(self.verify_opts.cargo.all_features, "--all-features")?;
        check_no_cargo_opt(self.verify_opts.cargo.no_default_features, "--no-default-features")?;
        check_no_cargo_opt(!self.verify_opts.cargo.features().is_empty(), "--features / -F")?;
        check_no_cargo_opt(!self.verify_opts.cargo.package.is_empty(), "--package / -p")?;
        check_no_cargo_opt(!self.verify_opts.cargo.exclude.is_empty(), "--exclude")?;
        check_no_cargo_opt(self.verify_opts.cargo.workspace, "--workspace")?;
        check_no_cargo_opt(self.verify_opts.cargo.manifest_path.is_some(), "--manifest-path")?;
        if let Some(input) = &self.input
            && !input.is_file()
        {
            return Err(Error::raw(
                ErrorKind::InvalidValue,
                format!(
                    "Invalid argument: Input invalid. `{}` is not a regular file.",
                    input.display()
                ),
            ));
        }
        Ok(())
    }
}

impl<T> ValidateArgs for Option<T>
where
    T: ValidateArgs,
{
    fn validate(&self) -> Result<(), Error> {
        self.as_ref().map_or(Ok(()), |inner| inner.validate())
    }
}

impl ValidateArgs for CargoKaniSubcommand {
    fn validate(&self) -> Result<(), Error> {
        match self {
            CargoKaniSubcommand::Autoharness(autoharness) => autoharness.validate(),
            CargoKaniSubcommand::Playback(playback) => playback.validate(),
            CargoKaniSubcommand::List(list) => list.validate(),
        }
    }
}

impl ValidateArgs for CargoKaniArgs {
    fn validate(&self) -> Result<(), Error> {
        self.verify_opts.validate()?;
        self.command.validate()?;
        Ok(())
    }
}

impl ValidateArgs for VerificationArgs {
    fn validate(&self) -> Result<(), Error> {
        self.common_args.validate()?;

        // check_unstable() calls: for each unstable option, check that the requisite unstable feature is provided.
        let unstable = || -> Result<(), Error> {
            self.common_args.check_unstable(
                self.concrete_playback.is_some(),
                "concrete-playback",
                UnstableFeature::ConcretePlayback,
            )?;

            self.common_args.check_unstable(
                !self.c_lib.is_empty(),
                "c-lib",
                UnstableFeature::CFfi,
            )?;

            self.common_args.check_unstable(
                self.gen_c,
                "gen-c",
                UnstableFeature::UnstableOptions,
            )?;

            self.common_args.check_unstable(
                !self.cbmc_args.is_empty(),
                "cbmc-args",
                UnstableFeature::UnstableOptions,
            )?;

            self.common_args.check_unstable(
                self.no_codegen,
                "no-codegen",
                UnstableFeature::UnstableOptions,
            )?;

            self.common_args.check_unstable(
                self.extra_pointer_checks,
                "extra-pointer-checks",
                UnstableFeature::UnstableOptions,
            )?;

            self.common_args.check_unstable(
                self.ignore_global_asm,
                "ignore-asm",
                UnstableFeature::UnstableOptions,
            )?;

            self.common_args.check_unstable(
                self.run_sanity_checks,
                "run-sanity-checks",
                UnstableFeature::UnstableOptions,
            )?;

            self.common_args.check_unstable(
                self.no_slice_formula,
                "no-slice-formula",
                UnstableFeature::UnstableOptions,
            )?;

            self.common_args.check_unstable(
                self.synthesize_loop_contracts,
                "synthesize-loop-contracts",
                UnstableFeature::UnstableOptions,
            )?;

            self.common_args.check_unstable(
                self.only_instrument,
                "only-instrument",
                UnstableFeature::UnstableOptions,
            )?;

            self.common_args.check_unstable(
                self.no_restrict_vtable,
                "no-restrict-vtable",
                UnstableFeature::RestrictVtable,
            )?;

            self.common_args.check_unstable(
                self.coverage,
                "coverage",
                UnstableFeature::SourceCoverage,
            )?;
            self.common_args.check_unstable(
                self.output_into_files,
                "output-into-files",
                UnstableFeature::UnstableOptions,
            )?;
            self.common_args.check_unstable(
                self.print_llbc,
                "print-llbc",
                UnstableFeature::Lean,
            )?;
            self.common_args.check_unstable(
                self.harness_timeout.is_some(),
                "harness-timeout",
                UnstableFeature::UnstableOptions,
            )?;
            self.common_args.check_unstable(
                self.no_assert_contracts,
                "no-assert",
                UnstableFeature::FunctionContracts,
            )?;

            self.common_args.check_unstable(
                self.prove_safety_only,
                "prove-safety-only",
                UnstableFeature::UnstableOptions,
            )?;

            self.common_args.check_unstable(
                self.export_json.is_some(),
                "export-json",
                UnstableFeature::ExportJson,
            )?;

            self.common_args.check_unstable(
                self.target_triple.is_some(),
                "target",
                UnstableFeature::UnstableOptions,
            )?;

            // Checked here, after the unstable gate, so that the error is about the triple and
            // not about a missing library folder or a compiler error deep in a cargo build.
            if let Some(triple) = &self.target_triple
                && !SUPPORTED_TARGETS.contains(&triple.as_str())
            {
                return Err(Error::raw(
                    ErrorKind::InvalidValue,
                    format!(
                        "Unsupported target `{triple}`: Kani can verify for {}.",
                        supported_targets_list()
                    ),
                ));
            }

            Ok(())
        };

        // Check for argument conflicts.
        let conflicting_options = || -> Result<(), Error> {
            let extra_unwind =
                self.cbmc_args.iter().any(|s| s.to_str().unwrap().starts_with("--unwind"));
            let natives_unwind = self.default_unwind.is_some() || self.unwind.is_some();

            // TODO: these conflicting flags reflect what's necessary to pass current tests unmodified.
            // We should consider improving the error messages slightly in a later pull request.
            if natives_unwind && extra_unwind {
                return Err(Error::raw(
                    ErrorKind::ArgumentConflict,
                    "Conflicting flags: unwind flags provided to kani and in --cbmc-args.",
                ));
            }
            if self.cbmc_args.contains(&OsString::from("--function")) {
                return Err(Error::raw(
                    ErrorKind::ArgumentConflict,
                    "Invalid flag: --function is not supported in Kani.",
                ));
            }
            if self.common_args.quiet && self.concrete_playback == Some(ConcretePlaybackMode::Print)
            {
                return Err(Error::raw(
                    ErrorKind::ArgumentConflict,
                    "Conflicting options: --concrete-playback=print and --quiet.",
                ));
            }
            if self.concrete_playback.is_some() && self.output_format() == OutputFormat::Old {
                return Err(Error::raw(
                    ErrorKind::ArgumentConflict,
                    "Conflicting options: --concrete-playback isn't compatible with \
                --output-format=old.",
                ));
            }
            if self.concrete_playback.is_some() && self.is_cross_target() {
                // Playback compiles and runs the generated test on the host.
                return Err(Error::raw(
                    ErrorKind::ArgumentConflict,
                    "Conflicting options: --concrete-playback runs on the host, so it isn't \
                compatible with --target for another platform.",
                ));
            }
            if !self.c_lib.is_empty() && self.is_cross_target() {
                // goto-cc compiles C sources with the host's C configuration, and when it
                // compiles them as part of a link, that configuration replaces the target's
                // machine model in the linked binary.
                return Err(Error::raw(
                    ErrorKind::ArgumentConflict,
                    "Conflicting options: --c-lib is compiled for the host, so it isn't \
                compatible with --target for another platform.",
                ));
            }
            if self.sarif.is_some() && self.output_format() == OutputFormat::Old {
                return Err(Error::raw(
                    ErrorKind::ArgumentConflict,
                    "Conflicting options: --sarif isn't compatible with --output-format=old.",
                ));
            }
            // `--output-format=old` bypasses CBMC's structured output entirely: `run_cbmc` mocks a
            // result with no properties, and treats a timeout as success. An export produced from
            // that would be indistinguishable from a real clean run.
            if self.export_json.is_some() && self.output_format() == OutputFormat::Old {
                return Err(Error::raw(
                    ErrorKind::ArgumentConflict,
                    "Conflicting options: --export-json isn't compatible with --output-format=old.",
                ));
            }
            if self.concrete_playback.is_some() && self.jobs().will_multithread() {
                // Concrete playback currently embeds a lot of assumptions about the order in which harnesses get called.
                return Err(Error::raw(
                    ErrorKind::ArgumentConflict,
                    "Conflicting options: --concrete-playback isn't compatible with --jobs specifying multiple threads.",
                ));
            }
            if self.sarif.is_some() && self.only_codegen {
                return Err(Error::raw(
                    ErrorKind::ArgumentConflict,
                    "Conflicting options: --sarif isn't compatible with --only-codegen.",
                ));
            }
            // `--only-instrument` stops before CBMC, so options that write or check verification
            // results, or that skip or change instrumentation, would silently do nothing.
            if self.only_instrument {
                for (requested, option) in [
                    (self.only_codegen, "--only-codegen"),
                    (self.no_codegen, "--no-codegen"),
                    (self.sarif.is_some(), "--sarif"),
                    (self.export_json.is_some(), "--export-json"),
                    (self.concrete_playback.is_some(), "--concrete-playback"),
                    (self.coverage, "--coverage"),
                    (self.synthesize_loop_contracts, "--synthesize-loop-contracts"),
                    (self.uses_llbc_backend(), &UnstableFeature::Lean.as_argument_string()),
                ] {
                    if requested {
                        return Err(Error::raw(
                            ErrorKind::ArgumentConflict,
                            format!(
                                "Conflicting options: --only-instrument isn't compatible with {option}."
                            ),
                        ));
                    }
                }
            }
            // The LLBC backend stops after codegen too (see `uses_llbc_backend`), so the same
            // holds for it: nothing would write the requested file.
            if self.uses_llbc_backend() {
                for (requested, option) in [
                    (self.sarif.is_some(), "--sarif"),
                    (self.export_json.is_some(), "--export-json"),
                ] {
                    if requested {
                        return Err(Error::raw(
                            ErrorKind::ArgumentConflict,
                            format!(
                                "Conflicting options: {option} isn't compatible with {}.",
                                UnstableFeature::Lean.as_argument_string()
                            ),
                        ));
                    }
                }
            }
            // Neither code-generation-only mode runs verification, so there is nothing to export.
            // `--only-codegen` would otherwise succeed without writing the file the user asked for,
            // and `--no-codegen` would write a document describing a run that never happened.
            if self.export_json.is_some() && (self.only_codegen || self.no_codegen) {
                let incompatible =
                    if self.only_codegen { "--only-codegen" } else { "--no-codegen" };
                return Err(Error::raw(
                    ErrorKind::ArgumentConflict,
                    format!(
                        "Conflicting options: --export-json isn't compatible with {incompatible}."
                    ),
                ));
            }
            if self.jobs().will_multithread()
                && self.output_format() != OutputFormat::Terse
                && !self.only_instrument
            {
                // More verbose output formats make it hard to interpret output right now when run in parallel.
                // This can be removed when we change up how results are printed.
                return Err(Error::raw(
                    ErrorKind::ArgumentConflict,
                    "Conflicting options: --jobs requires `--output-format=terse`",
                ));
            }
            if self.log_file.is_some() && self.output_format() == OutputFormat::Old {
                // `old` runs CBMC with inherited stdio instead of piping it, so neither
                // `kani_cbmc_output_filter` nor `process_output` runs and nothing but the
                // per-harness "Checking harness ..." lines reaches the log. Accepting the
                // combination would promise a verbose log and deliver an almost empty one,
                // while the raw CBMC output went to the terminal the log exists to keep clear.
                return Err(Error::raw(
                    ErrorKind::ArgumentConflict,
                    "Conflicting options: --log-file is not compatible with `--output-format=old`",
                ));
            }
            // TODO: error out for other CBMC-backend-specific arguments
            if self.common_args.unstable_features.contains(UnstableFeature::Lean)
                && !self.cbmc_args.is_empty()
            {
                return Err(Error::raw(
                    ErrorKind::ArgumentConflict,
                    format!(
                        "Conflicting options: --cbmc-args cannot be used with {}.",
                        UnstableFeature::Lean.as_argument_string()
                    ),
                ));
            }

            Ok(())
        };

        // Check for any deprecated/obsolete options, or providing an unstable flag that has since been stabilized.
        let deprecated_stabilized_obsolete = || -> Result<(), Error> {
            if self.write_json_symtab {
                return Err(Error::raw(
                    ErrorKind::ValueValidation,
                    "The `--write-json-symtab` option is obsolete.",
                ));
            }

            if self.restrict_vtable {
                return Err(Error::raw(
                    ErrorKind::ValueValidation,
                    format!(
                        "The restrict-vtable option is obsolete. Use `{}` instead.",
                        UnstableFeature::RestrictVtable.as_argument_string()
                    ),
                ));
            }

            Ok(())
        };

        unstable()?;
        conflicting_options()?;
        deprecated_stabilized_obsolete()?;

        // Bespoke validations that don't fit into any of the categories above.
        if let Some(randomize_layout) = self.randomize_layout
            && self.concrete_playback.is_some()
        {
            let random_seed = if let Some(seed) = randomize_layout {
                format!(" -Z layout-seed={seed}")
            } else {
                String::new()
            };

            println!(
                "Using concrete playback with --randomize-layout.\n\
                The produced tests will have to be played with the same rustc arguments:\n\
                -Z randomize-layout{random_seed}"
            );
        }

        if let Some(out_dir) = &self.target_dir
            && out_dir.exists()
            && !out_dir.is_dir()
        {
            return Err(Error::raw(
                ErrorKind::InvalidValue,
                format!(
                    "Invalid argument: `--target-dir` argument `{}` is not a directory",
                    out_dir.display()
                ),
            ));
        }
        reject_existing_dir("--sarif", self.sarif.as_deref())?;
        reject_existing_dir("--export-json", self.export_json.as_deref())?;

        Ok(())
    }
}

/// An output-file flag must not point at a directory: the write would fail only after
/// verification has run.
fn reject_existing_dir(flag: &str, path: Option<&Path>) -> Result<(), Error> {
    match path {
        Some(path) if path.is_dir() => Err(Error::raw(
            ErrorKind::InvalidValue,
            format!("Invalid argument: `{flag}` argument `{}` is a directory", path.display()),
        )),
        _ => Ok(()),
    }
}

pub(crate) fn validate_std_path(std_path: &Path) -> Result<(), Error> {
    if !std_path.exists() {
        Err(Error::raw(
            ErrorKind::InvalidValue,
            format!(
                "Invalid argument: `<STD_PATH>` argument `{}` does not exist",
                std_path.display()
            ),
        ))
    } else if !std_path.is_dir() {
        Err(Error::raw(
            ErrorKind::InvalidValue,
            format!(
                "Invalid argument: `<STD_PATH>` argument `{}` is not a directory",
                std_path.display()
            ),
        ))
    } else {
        let full_path = std_path.canonicalize()?;
        let dir = full_path.file_stem().unwrap();
        if dir != "library" {
            Err(Error::raw(
                ErrorKind::InvalidValue,
                format!(
                    "Invalid argument: Expected `<STD_PATH>` to point to the `library` folder \
                containing the standard library crates.\n\
                Found `{}` folder instead",
                    dir.to_string_lossy()
                ),
            ))
        } else {
            Ok(())
        }
    }
}

/// clap parser for `CbmcSolver`
#[derive(Clone, Debug)]
pub struct CbmcSolverValueParser(Vec<PossibleValue>);

impl CbmcSolverValueParser {
    pub fn new(values: impl Into<CbmcSolverValueParser>) -> Self {
        values.into()
    }
}

impl TypedValueParser for CbmcSolverValueParser {
    type Value = CbmcSolver;

    fn parse_ref(
        &self,
        cmd: &clap::builder::Command,
        arg: Option<&clap::builder::Arg>,
        value: &std::ffi::OsStr,
    ) -> Result<Self::Value, clap::error::Error> {
        let value = value.to_str().unwrap();
        // `value` is one of the possible `CbmcSolver` values or `bin=<binary>`
        let segments: Vec<&str> = value.split('=').collect();

        let mut err = clap::Error::new(ErrorKind::InvalidValue).with_cmd(cmd);
        err.insert(ContextKind::InvalidArg, ContextValue::String(arg.unwrap().to_string()));
        err.insert(ContextKind::InvalidValue, ContextValue::String(value.to_string()));

        if segments.len() == 2 {
            if segments[0] != "bin" {
                return Err(err);
            }
            return Ok(CbmcSolver::Binary(segments[1].into()));
        } else if segments.len() == 1 {
            let solver = CbmcSolver::from_str(value);
            return solver.map_err(|_| err);
        }
        Err(err)
    }

    /// Used for the help message
    fn possible_values(&self) -> Option<Box<dyn Iterator<Item = PossibleValue> + '_>> {
        Some(Box::new(self.0.iter().cloned()))
    }
}

impl<I, T> From<I> for CbmcSolverValueParser
where
    I: IntoIterator<Item = T>,
    T: Into<PossibleValue>,
{
    fn from(values: I) -> Self {
        Self(values.into_iter().map(|t| t.into()).collect())
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    #[test]
    fn check_arg_parsing() {
        let a = StandaloneArgs::try_parse_from(vec![
            "kani",
            "file.rs",
            "-Zunstable-options",
            "--cbmc-args",
            "--multiple",
            "args",
            "--here",
        ])
        .unwrap();
        assert_eq!(a.verify_opts.cbmc_args, vec!["--multiple", "args", "--here"]);
        let _b = StandaloneArgs::try_parse_from(vec![
            "kani",
            "file.rs",
            "-Zunstable-options",
            "--cbmc-args",
        ])
        .unwrap();
        // no assertion: the above might fail if it fails to allow 0 args to cbmc-args
    }

    /// Ensure users can pass multiple harnesses options and that the value is accumulated.
    #[test]
    fn check_multiple_harnesses() {
        let args =
            StandaloneArgs::try_parse_from("kani input.rs --harness a --harness b".split(" "))
                .unwrap();
        assert_eq!(args.verify_opts.harnesses, vec!["a".to_owned(), "b".to_owned()]);
    }

    #[test]
    fn check_multiple_harnesses_without_flag_fail() {
        let result = StandaloneArgs::try_parse_from(
            "kani input.rs --harness harness_1 harness_2".split(" "),
        );
        assert!(result.is_err());
        assert_eq!(result.unwrap_err().kind(), ErrorKind::ArgumentConflict);
    }

    #[test]
    fn check_multiple_packages() {
        // accepts repeated:
        let a = CargoKaniArgs::try_parse_from(vec!["cargo-kani", "-p", "a", "-p", "b"]).unwrap();
        assert_eq!(a.verify_opts.cargo.package, vec!["a".to_owned(), "b".to_owned()]);
        let b = CargoKaniArgs::try_parse_from(vec![
            "cargo-kani",
            "-p",
            "a", // no -p
            "b",
        ]);
        // BUG: should not accept sequential:
        // Related: https://github.com/model-checking/kani/issues/2025
        // This assert should ideally return an error, and the assertion should instead be assert!(b.is_err())
        assert!(b.is_ok());
    }

    fn check(args: &str, feature: Option<UnstableFeature>, pred: fn(StandaloneArgs) -> bool) {
        let mut res = parse_unstable_disabled(args);
        if let Some(unstable) = feature {
            // Should fail without -Z unstable-options.
            assert_eq!(res.unwrap_err().kind(), ErrorKind::MissingRequiredArgument);
            // Should succeed with -Z unstable-options.
            res = parse_unstable_enabled(args, unstable);
        }
        assert!(res.is_ok());
        assert!(pred(res.unwrap()));
    }

    macro_rules! check_unstable_flag {
        ($args:expr, $name:ident) => {
            check($args, Some(UnstableFeature::UnstableOptions), |p| p.verify_opts.$name)
        };
    }

    macro_rules! check_opt {
        ($args:expr, $require_unstable:expr, $name:ident, $expected:expr) => {
            check($args, $require_unstable, |p| p.verify_opts.$name == $expected)
        };
    }

    #[test]
    fn check_dry_run_fails() {
        // We don't support --dry-run anymore but we print a friendly reminder for now.
        let args = vec!["kani", "file.rs", "--dry-run"];
        let err =
            StandaloneArgs::try_parse_from(&args).unwrap().verify_opts.validate().unwrap_err();
        assert_eq!(err.kind(), ErrorKind::ValueValidation);
    }

    /// Kani should fail if the argument given is not a file.
    #[test]
    fn check_invalid_input_fails() {
        let args = vec!["kani", "."];
        let err = StandaloneArgs::try_parse_from(&args).unwrap().validate().unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidValue);
    }

    #[test]
    fn check_unwind_conflicts() {
        // --unwind cannot be called without --harness
        let args = vec!["kani", "file.rs", "--unwind", "3"];
        let err = StandaloneArgs::try_parse_from(args).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::MissingRequiredArgument);
    }

    fn parse_unstable_disabled(args: &str) -> Result<StandaloneArgs, Error> {
        let args = format!("kani file.rs {args}");
        let parse_res = StandaloneArgs::try_parse_from(args.split(' '))?;
        parse_res.verify_opts.validate()?;
        Ok(parse_res)
    }

    fn parse_unstable_enabled(
        args: &str,
        unstable: UnstableFeature,
    ) -> Result<StandaloneArgs, Error> {
        let args = format!("kani -Z {unstable} file.rs {args}");
        let parse_res = StandaloneArgs::try_parse_from(args.split(' '))?;
        parse_res.verify_opts.validate()?;
        Ok(parse_res)
    }

    #[test]
    fn check_restrict_vtable_unstable() {
        let res = parse_unstable_enabled("--output-format=terse", UnstableFeature::RestrictVtable)
            .unwrap();
        assert!(res.verify_opts.restrict_vtable());

        let res = parse_unstable_enabled("--no-restrict-vtable", UnstableFeature::RestrictVtable)
            .unwrap();
        assert!(!res.verify_opts.restrict_vtable());
    }

    #[test]
    fn check_restrict_cbmc_args() {
        check_opt!(
            "--cbmc-args --json-ui",
            Some(UnstableFeature::UnstableOptions),
            cbmc_args,
            vec!["--json-ui"]
        );
    }

    #[test]
    fn check_disable_slicing_unstable() {
        check_unstable_flag!("--no-slice-formula", no_slice_formula);
    }

    #[test]
    fn check_only_instrument_unstable() {
        // Also accepted with `-j` and the default output format: no CBMC output is printed.
        check_unstable_flag!("--only-instrument -j 4", only_instrument);
    }

    #[test]
    fn check_only_instrument_conflicts() {
        for other in [
            "--only-codegen",
            "--no-codegen",
            "--sarif out.sarif",
            "--export-json out.json -Z export-json",
            "--concrete-playback=print -Z concrete-playback",
            "--coverage -Z source-coverage",
            "--synthesize-loop-contracts",
            "-Z lean",
        ] {
            expect_validation_error(
                &format!("kani file.rs -Z unstable-options --only-instrument {other}"),
                ErrorKind::ArgumentConflict,
            );
        }
    }

    #[test]
    fn check_export_json_conflicts() {
        expect_validation_error(
            "kani file.rs -Z export-json --export-json out.json --output-format=old",
            ErrorKind::ArgumentConflict,
        );
        expect_validation_error(
            "kani file.rs -Z export-json --export-json out.json --only-codegen",
            ErrorKind::ArgumentConflict,
        );
        expect_validation_error(
            "kani file.rs -Z export-json -Z unstable-options --export-json out.json --no-codegen",
            ErrorKind::ArgumentConflict,
        );
        expect_validation_error(
            "kani file.rs -Z export-json -Z lean --export-json out.json",
            ErrorKind::ArgumentConflict,
        );
    }

    #[test]
    fn check_output_file_flags_reject_existing_directory() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("dir with spaces");
        std::fs::create_dir(&target).unwrap();
        for flags in [&["--sarif"][..], &["-Z", "export-json", "--export-json"][..]] {
            let mut args = vec![OsString::from("kani"), OsString::from("file.rs")];
            args.extend(flags.iter().map(OsString::from));
            args.push(target.as_os_str().to_os_string());
            let verify_opts = StandaloneArgs::try_parse_from(args).unwrap().verify_opts;
            assert_eq!(
                verify_opts.validate().unwrap_err().kind(),
                ErrorKind::InvalidValue,
                "{flags:?}"
            );
        }
    }

    #[test]
    fn check_log_file_conflicts() {
        // `old` bypasses the piped-output path that populates the log, so the
        // combination would silently produce an almost empty log file.
        expect_validation_error(
            "kani file.rs --log-file out.log --output-format=old",
            ErrorKind::ArgumentConflict,
        );
    }

    #[test]
    fn check_log_file_allowed_formats() {
        // The formats that do go through the piped-output path must keep working.
        // `validate` also checks the input is a regular file, so use a real one.
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("file.rs");
        std::fs::write(&input, "fn main() {}").unwrap();

        for format in ["terse", "regular"] {
            let args = StandaloneArgs::try_parse_from([
                "kani",
                input.to_str().unwrap(),
                "--log-file",
                "out.log",
                "--output-format",
                format,
            ])
            .unwrap();
            let result = args.validate();
            assert!(
                result.is_ok(),
                "--log-file should be accepted with --output-format={format}, got {:?}",
                result.err().map(|e| e.to_string())
            );
        }
    }

    #[test]
    fn check_export_json_unstable() {
        check_opt!(
            "--export-json results.json",
            Some(UnstableFeature::ExportJson),
            export_json,
            Some(PathBuf::from("results.json"))
        );
    }

    #[test]
    fn check_export_json_unstable_options_alone_is_not_sufficient() {
        let err =
            parse_unstable_enabled("--export-json results.json", UnstableFeature::UnstableOptions)
                .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::MissingRequiredArgument);
    }

    #[test]
    fn check_concrete_playback_unstable() {
        let check = |input: &str| {
            let args = input.split_whitespace();
            let result = StandaloneArgs::try_parse_from(args).unwrap().validate();
            assert!(result.is_err());

            let kind = result.unwrap_err().kind();
            assert!(matches!(kind, ErrorKind::MissingRequiredArgument), "Found {kind:?}");
        };

        check("kani file.rs --concrete-playback=inplace");
        check("kani file.rs --concrete-playback=print");
    }

    /// Check if parsing the given argument string results in the given error.
    fn expect_validation_error(arg: &str, err: ErrorKind) {
        let args = StandaloneArgs::try_parse_from(arg.split_whitespace()).unwrap();
        assert_eq!(args.verify_opts.validate().unwrap_err().kind(), err);
    }

    #[test]
    fn check_concrete_playback_conflicts() {
        expect_validation_error(
            "kani --concrete-playback=print --quiet -Z concrete-playback test.rs",
            ErrorKind::ArgumentConflict,
        );
        expect_validation_error(
            "kani --concrete-playback=inplace --output-format=old -Z concrete-playback test.rs",
            ErrorKind::ArgumentConflict,
        );
    }

    #[test]
    fn check_sarif_parsing() {
        let args = parse_unstable_disabled("--sarif out.sarif").unwrap();
        assert_eq!(args.verify_opts.sarif, Some(PathBuf::from("out.sarif")));
    }

    #[test]
    fn check_sarif_conflicts() {
        expect_validation_error(
            "kani file.rs --sarif out.sarif --output-format=old",
            ErrorKind::ArgumentConflict,
        );
        expect_validation_error(
            "kani file.rs --sarif out.sarif --only-codegen",
            ErrorKind::ArgumentConflict,
        );
        expect_validation_error(
            "kani file.rs -Z lean --sarif out.sarif",
            ErrorKind::ArgumentConflict,
        );
    }

    #[test]
    fn check_enable_stubbing() {
        let res = parse_unstable_disabled("--harness foo").unwrap();
        assert!(!res.verify_opts.is_stubbing_enabled());

        let res = parse_unstable_disabled("--harness foo -Z stubbing").unwrap();
        assert!(res.verify_opts.is_stubbing_enabled());

        // `-Z stubbing` can now be called with concrete playback.
        let res = parse_unstable_disabled(
            "--harness foo --concrete-playback=print -Z concrete-playback -Z stubbing",
        )
        .unwrap();
        // Note that `res.validate()` fails because input file does not exist.
        assert!(matches!(res.verify_opts.validate(), Ok(())));
    }

    #[test]
    fn check_features_parsing() {
        fn parse(args: &[&str]) -> Vec<String> {
            CargoKaniArgs::try_parse_from(args).unwrap().verify_opts.cargo.features()
        }

        // spaces, commas, multiple repeated args, all ok
        assert_eq!(parse(&["kani", "--features", "a b c"]), ["a", "b", "c"]);
        assert_eq!(parse(&["kani", "--features", "a,b,c"]), ["a", "b", "c"]);
        assert_eq!(parse(&["kani", "--features", "a", "--features", "b,c"]), ["a", "b", "c"]);
        assert_eq!(parse(&["kani", "--features", "a b", "-Fc"]), ["a", "b", "c"]);
    }

    #[test]
    fn check_kani_playback() {
        let input = "kani playback file.rs -- dummy".split_whitespace();
        let args = StandaloneArgs::try_parse_from(input).unwrap();
        assert_eq!(args.input, None);
        assert!(matches!(args.command, Some(StandaloneSubcommand::Playback(..))));
    }

    #[test]
    fn check_standalone_does_not_accept_cargo_opts() {
        fn check_invalid_args<'a, I>(args: I)
        where
            I: IntoIterator<Item = &'a str>,
        {
            let err = StandaloneArgs::try_parse_from(args).unwrap().validate().unwrap_err();
            assert_eq!(err.kind(), ErrorKind::UnknownArgument)
        }

        check_invalid_args("kani input.rs --bins".split_whitespace());
        check_invalid_args("kani input.rs --bin Binary".split_whitespace());
        check_invalid_args("kani input.rs --lib".split_whitespace());

        check_invalid_args("kani input.rs --all-features".split_whitespace());
        check_invalid_args("kani input.rs --no-default-features".split_whitespace());
        check_invalid_args("kani input.rs --features feat".split_whitespace());
        check_invalid_args("kani input.rs --manifest-path pkg/Cargo.toml".split_whitespace());
        check_invalid_args("kani input.rs --workspace".split_whitespace());
        check_invalid_args("kani input.rs --package foo".split_whitespace());
        check_invalid_args("kani input.rs --exclude bar --workspace".split_whitespace());
    }

    #[test]
    fn check_cbmc_args_lean_backend() {
        let args = "kani input.rs -Z lean -Z unstable-options --cbmc-args --object-bits 10"
            .split_whitespace();
        let err = StandaloneArgs::try_parse_from(args).unwrap().validate().unwrap_err();
        assert_eq!(err.kind(), ErrorKind::ArgumentConflict);
    }

    #[test]
    fn check_no_assert_contracts() {
        let args = "kani input.rs --no-assert-contracts".split_whitespace();
        let err = StandaloneArgs::try_parse_from(args).unwrap().validate().unwrap_err();
        assert_eq!(err.kind(), ErrorKind::MissingRequiredArgument);
    }

    /// `autoharness` verifies harnesses in parallel by default, which requires terse output.
    /// Check each combination of explicitly passed / defaulted `--jobs` and `--output-format`.
    #[test]
    fn check_autoharness_parallel_defaults() {
        let effective = |extra: &str| {
            let args = format!("kani autoharness -Z autoharness {extra} input.rs");
            let parsed = StandaloneArgs::try_parse_from(args.split_whitespace()).unwrap();
            let Some(StandaloneSubcommand::Autoharness(mut autoharness)) = parsed.command else {
                panic!("expected the autoharness subcommand");
            };
            autoharness.verify_opts.apply_autoharness_parallel_defaults();
            (autoharness.verify_opts.jobs(), autoharness.verify_opts.output_format())
        };

        // Neither option passed: parallel with terse output.
        assert_eq!(effective(""), (NumThreads::ThreadPoolDefault, OutputFormat::Terse));
        // Only `--jobs`: the user's thread count, plus the terse output it requires.
        assert_eq!(effective("--jobs=4"), (NumThreads::UserSpecified(4), OutputFormat::Terse));
        // Only `--output-format=terse`: parallel, since terse is what parallel needs.
        assert_eq!(
            effective("--output-format=terse"),
            (NumThreads::ThreadPoolDefault, OutputFormat::Terse)
        );
        // A more verbose format opts back into sequential verification.
        assert_eq!(
            effective("--output-format=regular"),
            (NumThreads::NoMultithreading, OutputFormat::Regular)
        );
        assert_eq!(
            effective("--output-format=old"),
            (NumThreads::NoMultithreading, OutputFormat::Old)
        );

        // Applying the defaults is idempotent, and plain verification is unaffected.
        let args = "kani input.rs".split_whitespace();
        let parsed = StandaloneArgs::try_parse_from(args).unwrap();
        assert_eq!(parsed.verify_opts.jobs(), NumThreads::NoMultithreading);
        assert_eq!(parsed.verify_opts.output_format(), OutputFormat::Regular);
    }

    /// `--jobs` with an explicitly requested non-terse format stays an error, for `autoharness`
    /// (where the defaults cannot silently override the user) as well as plain verification.
    #[test]
    fn check_jobs_still_requires_terse() {
        for args in [
            "kani autoharness -Z autoharness --jobs=4 --output-format=regular input.rs",
            "kani --jobs=4 input.rs",
        ] {
            let mut parsed = StandaloneArgs::try_parse_from(args.split_whitespace()).unwrap();
            if let Some(StandaloneSubcommand::Autoharness(autoharness)) = &mut parsed.command {
                autoharness.verify_opts.apply_autoharness_parallel_defaults();
            }
            let err = parsed.validate().unwrap_err();
            assert_eq!(err.kind(), ErrorKind::ArgumentConflict, "for `{args}`");
        }
    }

    /// A target triple that is not the host's, whatever the host is.
    fn other_target() -> &'static str {
        if HOST_TARGET == "riscv64gc-unknown-linux-gnu" {
            "x86_64-unknown-linux-gnu"
        } else {
            "riscv64gc-unknown-linux-gnu"
        }
    }

    #[test]
    fn check_c_lib_conflicts_with_cross_target() {
        let args = format!(
            "kani input.rs -Z unstable-options -Z c-ffi --c-lib lib.c --target {}",
            other_target()
        );
        let err = StandaloneArgs::try_parse_from(args.split_whitespace())
            .unwrap()
            .verify_opts
            .validate()
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::ArgumentConflict);

        let args = format!(
            "kani input.rs -Z unstable-options -Z c-ffi --c-lib lib.c --target {HOST_TARGET}"
        );
        StandaloneArgs::try_parse_from(args.split_whitespace())
            .unwrap()
            .verify_opts
            .validate()
            .unwrap();
    }

    /// `verify-std` and `autoharness --std` build against Kani's host-only `no_core` library, so
    /// both refuse `--target`. Each case fails on the target before the std path is checked.
    #[test]
    fn check_std_verification_rejects_target() {
        for args in [
            "kani verify-std library -Z unstable-options --target",
            "kani autoharness --std library -Z unstable-options -Z autoharness --target",
        ] {
            let args = format!("{args} {}", other_target());
            let err = StandaloneArgs::try_parse_from(args.split_whitespace())
                .unwrap()
                .validate()
                .unwrap_err();
            assert_eq!(err.kind(), ErrorKind::ArgumentConflict, "for `{args}`");
        }
    }

    /// `--target` is checked against `SUPPORTED_TARGETS` before anything is built, including the
    /// empty string, which would otherwise resolve to the `targets/` folder itself.
    #[test]
    fn check_target_must_be_supported() {
        for target in ["x86_64-unknown-linux-musl", "thumbv7em-none-eabihf", ""] {
            let mut args: Vec<&str> =
                "kani input.rs -Z unstable-options --target".split_whitespace().collect();
            args.push(target);
            let err =
                StandaloneArgs::try_parse_from(args).unwrap().verify_opts.validate().unwrap_err();
            assert_eq!(err.kind(), ErrorKind::InvalidValue, "for `{target}`");
        }
        for target in SUPPORTED_TARGETS {
            let args = format!("kani input.rs -Z unstable-options --target {target}");
            StandaloneArgs::try_parse_from(args.split_whitespace())
                .unwrap()
                .verify_opts
                .validate()
                .unwrap();
        }
    }
}
