// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use crate::args::OutputFormat;
use crate::call_cbmc::{FailedProperties, VerificationStatus};
use crate::cbmc_output_parser::{CheckStatus, ListedProperty, ParserItem, Property, TraceItem};
use crate::coverage::cov_results::CoverageResults;
use console::style;
use once_cell::sync::Lazy;
use regex::Regex;
use rustc_demangle::demangle;
use std::collections::HashMap;
use std::path::PathBuf;

type CbmcAltDescriptions = HashMap<&'static str, Vec<(&'static str, Option<&'static str>)>>;

/// Hash map that relates property classes with descriptions, used by
/// `get_readable_description` to provide user friendly descriptions.
/// See the comment in `get_readable_description` for more information on
/// how this data structure is used.
static CBMC_ALT_DESCRIPTIONS: Lazy<CbmcAltDescriptions> = Lazy::new(|| {
    let mut map = HashMap::new();
    map.insert("error_label", vec![]);
    map.insert("division-by-zero", vec![("division by zero", None)]);
    map.insert("enum-range-check", vec![("enum range check", None)]);
    map.insert(
        "undefined-shift",
        vec![
            ("shift distance is negative", None),
            ("shift distance too large", None),
            ("shift operand is negative", None),
            ("shift of non-integer type", None),
        ],
    );
    map.insert(
        "overflow",
        vec![
            ("result of signed mod is not representable", None),
            ("arithmetic overflow on signed type conversion", None),
            ("arithmetic overflow on signed division", None),
            ("arithmetic overflow on signed unary minus", None),
            ("arithmetic overflow on signed shl", None),
            ("arithmetic overflow on unsigned unary minus", None),
            ("arithmetic overflow on signed +", Some("arithmetic overflow on signed addition")),
            ("arithmetic overflow on signed -", Some("arithmetic overflow on signed subtraction")),
            (
                "arithmetic overflow on signed *",
                Some("arithmetic overflow on signed multiplication"),
            ),
            ("arithmetic overflow on unsigned +", Some("arithmetic overflow on unsigned addition")),
            (
                "arithmetic overflow on unsigned -",
                Some("arithmetic overflow on unsigned subtraction"),
            ),
            (
                "arithmetic overflow on unsigned *",
                Some("arithmetic overflow on unsigned multiplication"),
            ),
            ("arithmetic overflow on floating-point typecast", None),
            ("arithmetic overflow on floating-point division", None),
            ("arithmetic overflow on floating-point addition", None),
            ("arithmetic overflow on floating-point subtraction", None),
            ("arithmetic overflow on floating-point multiplication", None),
            ("arithmetic overflow on unsigned to signed type conversion", None),
            ("arithmetic overflow on float to signed integer type conversion", None),
            ("arithmetic overflow on signed to unsigned type conversion", None),
            ("arithmetic overflow on unsigned to unsigned type conversion", None),
            ("arithmetic overflow on float to unsigned integer type conversion", None),
        ],
    );
    map.insert(
        "NaN",
        vec![
            ("NaN on +", Some("NaN on addition")),
            ("NaN on -", Some("NaN on subtraction")),
            ("NaN on /", Some("NaN on division")),
            ("NaN on *", Some("NaN on multiplication")),
        ],
    );
    map.insert(
        "pointer_arithmetic",
        vec![
            ("pointer relation: deallocated dynamic object", None),
            ("pointer relation: dead object", None),
            ("pointer relation: pointer NULL", None),
            ("pointer relation: pointer invalid", None),
            ("pointer relation: pointer outside dynamic object bounds", None),
            ("pointer relation: pointer outside object bounds", None),
            ("pointer relation: invalid integer address", None),
            ("pointer arithmetic: deallocated dynamic object", None),
            ("pointer arithmetic: dead object", None),
            ("pointer arithmetic: pointer NULL", None),
            ("pointer arithmetic: pointer invalid", None),
            ("pointer arithmetic: pointer outside dynamic object bounds", None),
            ("pointer arithmetic: pointer outside object bounds", None),
            ("pointer arithmetic: invalid integer address", None),
        ],
    );
    map.insert(
        "pointer_dereference",
        vec![
            (
                "dereferenced function pointer must be",
                Some("dereference failure: invalid function pointer"),
            ),
            ("dereference failure: pointer NULL", None),
            ("dereference failure: pointer invalid", None),
            ("dereference failure: deallocated dynamic object", None),
            ("dereference failure: dead object", None),
            ("dereference failure: pointer outside dynamic object bounds", None),
            ("dereference failure: pointer outside object bounds", None),
            ("dereference failure: invalid integer address", None),
        ],
    );
    // These are very hard to understand without more context.
    map.insert(
        "pointer_primitives",
        vec![
            ("pointer invalid", None),
            ("deallocated dynamic object", Some("pointer to deallocated dynamic object")),
            ("dead object", Some("pointer to dead object")),
            ("pointer outside dynamic object bounds", None),
            ("pointer outside object bounds", None),
            ("invalid integer address", None),
        ],
    );
    map.insert(
        "array_bounds",
        vec![
            ("lower bound", Some("index out of bounds")),
            // This one is redundant:
            // ("dynamic object upper bound", Some("access out of bounds")),
            (
                "upper bound",
                Some("index out of bounds: the length is less than or equal to the given index"),
            ),
        ],
    );
    map.insert(
        "bit_count",
        vec![
            ("count trailing zeros is undefined for value zero", None),
            ("count leading zeros is undefined for value zero", None),
        ],
    );
    map.insert("memory-leak", vec![("dynamically allocated memory never freed", None)]);
    // These pre-conditions should not print temporary variables since they are embedded in the libc implementation.
    // They are added via `__CPROVER_precondition`.
    // map.insert("precondition_instance": vec![]);
    map
});

const UNSUPPORTED_CONSTRUCT_DESC: &str = "is not currently supported by Kani";
const UNWINDING_ASSERT_DESC: &str = "unwinding assertion loop";
const UNWINDING_ASSERT_REC_DESC: &str = "recursion unwinding assertion";
const UNDEFINED_FUNCTION_DESC: &str = "undefined function should be unreachable";
const VACUITY_COVER_DESC: &str = kani_metadata::AUTOHARNESS_VACUITY_COVER_PREFIX;
const CONTRACT_VACUITY_COVER_DESC: &str = kani_metadata::CONTRACT_VACUITY_COVER;
const CONTRACT_PRECONDITION_COVER_DESC: &str = kani_metadata::CONTRACT_PRECONDITION_COVER;

/// An internal cover of a contract check: its description, and the function of
/// `kani::internal` that reaches it. A cover is this cover only if it is internal (see
/// [`is_internal_cover`]) and both match, so that a user cover with the same description is
/// still a user cover.
struct ContractCover {
    description: &'static str,
    function: &'static str,
}

/// The cover that `kani::internal::contract_check_mode` reaches when the check starts.
const CHECK_COVER: ContractCover =
    ContractCover { description: CONTRACT_VACUITY_COVER_DESC, function: "contract_check_mode" };

/// The cover that `kani::internal::contract_precondition_holds` reaches when the check assumed
/// the precondition.
const PRECONDITION_COVER: ContractCover = ContractCover {
    description: CONTRACT_PRECONDITION_COVER_DESC,
    function: "contract_precondition_holds",
};

impl ParserItem {
    /// Determines if an item must be skipped or not.
    ///
    /// A message without text, which CBMC prints when it runs out of memory while printing the
    /// message (see [`ParserItem::Message`]), is skipped too: its text is printed with the next
    /// message.
    fn must_be_skipped(&self) -> bool {
        matches!(&self, ParserItem::Message { message_text, .. } if message_text.is_empty() || message_text.starts_with("Building error trace") || message_text.starts_with("VERIFICATION"))
    }
}

/// This is called "live" as CBMC output is streamed in, and we
/// filter and transform it into the format we expect.
///
/// This will output "messages" live as they stream in if `output_format` is
/// set to `regular` but will otherwise not print. When a log file path is provided, output is
/// redirected to the log file instead.
pub fn kani_cbmc_output_filter(
    item: ParserItem,
    extra_ptr_checks: bool,
    quiet: bool,
    output_format: &OutputFormat,
    log_file: Option<&PathBuf>,
) -> Option<ParserItem> {
    // Some items (e.g., messages) are skipped.
    // We could also process them and decide to skip later.
    if item.must_be_skipped() {
        return None;
    }
    let processed_item = process_item(item, extra_ptr_checks);
    // Both formatting and printing could be handled by objects which
    // implement a trait `Printer`.
    if !quiet {
        let formatted_item = format_item(&processed_item, output_format);
        if let Some(fmt_item) = formatted_item {
            if let Some(log_path) = log_file {
                if let Err(e) = crate::log_file::append_line(log_path, &fmt_item) {
                    eprintln!(
                        "Failed to write CBMC output to log file {}: {}",
                        log_path.display(),
                        e
                    );
                }
            } else {
                println!("{fmt_item}");
            }
        }
    }
    Some(processed_item)
}

/// Processes a `ParserItem`. In general, all items are returned as they are,
/// except for:
///  * Error messages, which may be edited.
///  * Verification results, which must be postprocessed.
fn process_item(item: ParserItem, extra_ptr_checks: bool) -> ParserItem {
    match item {
        ParserItem::Result { result } => {
            let postprocessed_result = postprocess_result(result, extra_ptr_checks);
            ParserItem::Result { result: postprocessed_result }
        }
        ParserItem::Message { ref message_type, .. } if message_type == "ERROR" => {
            postprocess_error_message(item)
        }
        item => item,
    }
}

/// Returns an optional formatted item based on the output format
fn format_item(item: &ParserItem, output_format: &OutputFormat) -> Option<String> {
    match output_format {
        OutputFormat::Old => todo!(),
        OutputFormat::Regular => format_item_regular(item),
        OutputFormat::Terse => format_item_terse(item),
    }
}

/// Formats an item using the regular output format
fn format_item_regular(item: &ParserItem) -> Option<String> {
    match item {
        ParserItem::Program { program } => Some(program.to_string()),
        ParserItem::Message { message_text, .. } => Some(message_text.to_string()),
        ParserItem::Properties { properties } => Some(format_properties(properties)),
        _ => None,
    }
}

/// Formats the properties listed by `--show-properties`
fn format_properties(properties: &[ListedProperty]) -> String {
    let mut result_str = String::from("\nPROPERTIES:\n");
    for (index, prop) in (1..).zip(properties) {
        result_str.push_str(&format!("Check {index}: {}\n", prop.name));
        result_str.push_str(&format!("\t - Description: \"{}\"\n", prop.description));
        if !prop.source_location.is_missing() {
            result_str.push_str(&format!("\t - Location: {}\n", prop.source_location));
        }
        result_str.push('\n');
    }
    result_str
}

/// Formats an item using the terse output format
fn format_item_terse(_item: &ParserItem) -> Option<String> {
    None
}

/// Formats a result item (i.e., the complete set of verification checks).
/// This could be split into two functions for clarity, but at the moment
/// it uses the flag `show_checks` which depends on the output format.
///
/// This function reports the results of normal checks (e.g. assertions and
/// arithmetic overflow checks) and cover properties (specified using the
/// `kani::cover` macro) separately. Cover properties currently do not impact
/// the overall verification success or failure, except that a harness fails
/// when one of Kani's internal vacuity covers is not satisfied (see [vacuity]).
///
/// TODO: We could `write!` to `result_str` instead
/// <https://github.com/model-checking/kani/issues/1480>
pub fn format_result(
    properties: &Vec<Property>,
    status: VerificationStatus,
    should_panic: bool,
    failed_properties: FailedProperties,
    show_checks: bool,
) -> String {
    let mut result_str = String::new();
    let mut number_checks_failed = 0;
    let mut number_checks_unreachable = 0;
    let mut number_checks_undetermined = 0;
    let mut failed_tests: Vec<&Property> = vec![];

    // cover checks
    let mut number_covers_satisfied = 0;
    let mut number_covers_undetermined = 0;
    let mut number_covers_unreachable = 0;
    let mut number_covers_unsatisfiable = 0;
    // The internal contract covers that make a harness vacuous are listed, but not counted.
    let mut number_internal_covers = 0;

    if show_checks {
        result_str.push_str("\nRESULTS:\n");
    }

    for (index, prop) in (1..).zip(properties) {
        let name = prop.property_name();
        let status = &prop.status;
        let description = &prop.description;
        let location = &prop.source_location;

        if is_internal_contract_cover(prop) {
            number_internal_covers += 1;
        } else {
            match status {
                CheckStatus::Failure => {
                    number_checks_failed += 1;
                    failed_tests.push(prop);
                }
                CheckStatus::Undetermined => {
                    if prop.is_cover_property() {
                        number_covers_undetermined += 1;
                    } else {
                        number_checks_undetermined += 1;
                    }
                }
                CheckStatus::Unreachable => {
                    if prop.is_cover_property() {
                        number_covers_unreachable += 1;
                    } else {
                        number_checks_unreachable += 1;
                    }
                }
                CheckStatus::Satisfied => {
                    assert!(prop.is_cover_property());
                    number_covers_satisfied += 1;
                }
                CheckStatus::Unsatisfiable => {
                    assert!(prop.is_cover_property());
                    number_covers_unsatisfiable += 1;
                }
                _ => (),
            }
        }

        if show_checks {
            let check_id = format!("Check {index}: {name}\n");
            let status_msg = format!("\t - Status: {status}\n");
            let description_msg = format!("\t - Description: \"{description}\"\n");

            result_str.push_str(&check_id);
            result_str.push_str(&status_msg);
            result_str.push_str(&description_msg);

            if !location.is_missing() {
                let location_msg = format!("\t - Location: {location}\n");
                result_str.push_str(&location_msg);
            }
            result_str.push('\n');
        }
    }

    if show_checks {
        result_str.push_str("\nSUMMARY:");
    } else {
        result_str.push_str("\nVERIFICATION RESULT:");
    }

    let number_cover_properties = number_covers_satisfied
        + number_covers_unreachable
        + number_covers_unsatisfiable
        + number_covers_undetermined;

    let number_properties = properties.len() - number_cover_properties - number_internal_covers;

    let summary = format!("\n ** {number_checks_failed} of {number_properties} failed");
    result_str.push_str(&summary);

    let mut other_status = Vec::<String>::new();
    if number_checks_undetermined > 0 {
        let undetermined_str = format!("{number_checks_undetermined} undetermined");
        other_status.push(undetermined_str);
    }
    if number_checks_unreachable > 0 {
        let unreachable_str = format!("{number_checks_unreachable} unreachable");
        other_status.push(unreachable_str);
    }
    if !other_status.is_empty() {
        result_str.push_str(" (");
        result_str.push_str(&other_status.join(","));
        result_str.push(')');
    }
    result_str.push('\n');

    if number_cover_properties > 0 {
        // Print a summary line for cover properties
        let summary = format!(
            "\n ** {number_covers_satisfied} of {number_cover_properties} cover properties satisfied"
        );
        result_str.push_str(&summary);
        let mut other_status = Vec::<String>::new();
        if number_covers_undetermined > 0 {
            let undetermined_str = format!("{number_covers_undetermined} undetermined");
            other_status.push(undetermined_str);
        }
        if number_covers_unreachable > 0 {
            let unreachable_str = format!("{number_covers_unreachable} unreachable");
            other_status.push(unreachable_str);
        }
        if !other_status.is_empty() {
            result_str.push_str(" (");
            result_str.push_str(&other_status.join(","));
            result_str.push(')');
        }
        result_str.push('\n');
        result_str.push('\n');
    }

    for prop in failed_tests {
        let failure_message = build_failure_message(prop.description.clone(), &prop.trace.clone());
        result_str.push_str(&failure_message);
    }
    for vacuity in properties.iter().filter_map(vacuity) {
        let vacuity_line = format!("{}\n", vacuity.message());
        result_str.push_str(&vacuity_line);
    }

    let verification_result = if status == VerificationStatus::Success {
        style("SUCCESSFUL").green()
    } else {
        style("FAILED").red()
    };
    // A vacuous harness fails because it checks nothing, not because of the panics, which happen
    // before the check, if at all.
    let vacuous = || properties.iter().find_map(vacuity);
    let should_panic_info = if should_panic && let Some(vacuity) = vacuous() {
        vacuity.should_panic_suffix()
    } else if should_panic {
        match failed_properties {
            FailedProperties::None => " (encountered no panics, but at least one was expected)",
            FailedProperties::PanicsOnly => " (encountered one or more panics as expected)",
            FailedProperties::Other => {
                " (encountered failures other than panics, which were unexpected)"
            }
            FailedProperties::Error => " (encountered a solver error)",
        }
    } else {
        ""
    };
    let overall_result = format!("\nVERIFICATION:- {verification_result}{should_panic_info}\n");
    result_str.push_str(&overall_result);

    // Ideally, we should generate two `ParserItem::Message` and push them
    // into the parser iterator so they are the next messages to be processed.
    // However, we haven't figured out the best way to do this for now.
    // <https://github.com/model-checking/kani/issues/1432>
    if has_check_failure(properties, UNSUPPORTED_CONSTRUCT_DESC) {
        result_str.push_str(
            "** WARNING: A Rust construct that is not currently supported \
        by Kani was found to be reachable. Check the results for \
        more details.\n",
        );
    }
    if has_unwinding_assertion_failures(properties) {
        result_str.push_str("[Kani] info: Verification output shows one or more unwinding failures.\n\
        [Kani] tip: Consider increasing the unwinding value or disabling `--unwinding-assertions`.\n");
    }

    result_str
}

/// Separate checks into coverage and non-coverage based on property class and
/// format them separately for `--coverage`. Then we report both verification
/// and processed coverage results.
///
/// Note: The reporting of coverage results should be removed once `kani-cov` is
/// introduced.
pub fn format_coverage(
    properties: &[Property],
    cov_results: &CoverageResults,
    status: VerificationStatus,
    should_panic: bool,
    failed_properties: FailedProperties,
    show_checks: bool,
) -> String {
    let (_coverage_checks, non_coverage_checks): (Vec<Property>, Vec<Property>) =
        properties.iter().cloned().partition(|x| x.property_class() == "code_coverage");

    let verification_output =
        format_result(&non_coverage_checks, status, should_panic, failed_properties, show_checks);
    let cov_results_intro = "Source-based code coverage results:";
    let result = format!("{verification_output}\n{cov_results_intro}\n\n{cov_results}");

    result
}

/// Attempts to build a message for a failed property with as much detailed
/// information on the source location as possible.
fn build_failure_message(description: String, trace: &Option<Vec<TraceItem>>) -> String {
    let backup_failure_message = format!("Failed Checks: {description}\n");
    if trace.is_none() {
        return backup_failure_message;
    }
    let failure_trace = trace.clone().unwrap();

    let failure_source_wrap = failure_trace[failure_trace.len() - 1].source_location.clone();
    if failure_source_wrap.is_none() {
        return backup_failure_message;
    }
    let failure_source = failure_source_wrap.unwrap();

    if let Some(failure_file) = failure_source.file
        && let Some(failure_function) = failure_source.function
        && let Some(failure_line) = failure_source.line
    {
        return format!(
            "Failed Checks: {description}\n File: \"{failure_file}\", line {failure_line}, in {failure_function}\n"
        );
    }
    backup_failure_message
}

/// Edits an error message.
///
/// At present, we only know one case where CBMC emits an error message, related
/// to `--object-bits` being too low. The message is edited to show Kani
/// options.
fn postprocess_error_message(message: ParserItem) -> ParserItem {
    if let ParserItem::Message { ref message_text, message_type: _ } = message
        && message_text.contains("use the `--object-bits n` option")
    {
        ParserItem::Message {
            message_text: message_text
                .replace("--object-bits ", "-Z unstable-options --cbmc-args --object-bits "),
            message_type: String::from("ERROR"),
        }
    } else {
        message
    }
}

/// Postprocess verification results to check for certain cases (e.g. a reachable unsupported construct or a failed
/// unwinding assertion), and update the results of impacted checks accordingly.
///
/// This postprocessing follows the same steps:
///     1. Change all "SUCCESS" results to "UNDETERMINED" if the reachability check
///     for a Rust construct that is not currently supported by Kani failed, since
///     the missing exploration of execution paths through the unsupported construct
///     may hide failures
///     2. Change a check's result from "SUCCESS" to "UNREACHABLE" if its
///     reachability check's result was "SUCCESS"
///     3. Change results from "SUCCESS" to "UNDETERMINED" if an unwinding
///     assertion failed, since the insufficient unwinding may cause some execution
///     paths to be left unexplored.
///
///     Additionally, print a message at the end of the output that indicates if any
///     of the special cases above was hit.
pub fn postprocess_result(properties: Vec<Property>, extra_ptr_checks: bool) -> Vec<Property> {
    // First, determine if there are reachable unsupported constructs or unwinding assertions
    let has_reachable_unsupported_constructs =
        has_check_failure(&properties, UNSUPPORTED_CONSTRUCT_DESC);
    let has_failed_unwinding_asserts = has_unwinding_assertion_failures(&properties);
    // Then, determine if there are reachable undefined functions, and change
    // their description to highlight this fact
    let (properties_with_undefined, has_reachable_undefined_functions) =
        modify_undefined_function_checks(properties);
    // Split all properties into two groups: Regular properties and reachability checks
    let (properties_without_reachs, reach_checks) = filter_reach_checks(properties_with_undefined);
    // Filter out successful sanity checks introduced during compilation
    let properties_without_sanity_checks = filter_sanity_checks(properties_without_reachs);
    // Annotate properties with the results of reachability checks
    let properties_annotated =
        annotate_properties_with_reach_results(properties_without_sanity_checks, reach_checks);
    // Remove reachability check IDs from regular property descriptions
    let properties_without_ids = remove_check_ids_from_description(properties_annotated);

    // Filter out extra pointer checks if needed
    let properties_filtered = if !extra_ptr_checks {
        filter_ptr_checks(properties_without_ids)
    } else {
        properties_without_ids
    };
    let has_fundamental_failures = has_reachable_unsupported_constructs
        || has_failed_unwinding_asserts
        || has_reachable_undefined_functions;

    let updated_properties =
        update_properties_with_reach_status(properties_filtered, has_fundamental_failures);
    let results_after_code_coverage = update_results_of_code_covererage_checks(updated_properties);
    let results_after_cover_checks = update_results_of_cover_checks(results_after_code_coverage);
    filter_contract_vacuity_cover(results_after_cover_checks)
}

/// Remove the covers that a `proof_for_contract` harness reaches when it starts the contract
/// check (see `kani::internal::contract_check_mode`), and when the check assumed the
/// precondition (see `kani::internal::contract_precondition_holds`), unless no execution reaches
/// one of them, which makes the harness vacuous. They are internal checks, so they do not show up
/// in the results or count as cover properties of the harness. Only the first cover that no
/// execution reaches is kept: if no execution reaches the check, none satisfies the precondition
/// either. An automatic harness run with `--constructor-args` has its own vacuity cover, which
/// comes before the contract check, so its cover of the contract check is always removed. Only
/// such a harness has that cover (see [`is_autoharness_cover`]); other automatic harnesses use the
/// covers of the contract check, as `proof_for_contract` harnesses do.
fn filter_contract_vacuity_cover(properties: Vec<Property>) -> Vec<Property> {
    let has_autoharness_cover = properties.iter().any(is_autoharness_cover);
    let check_unreached =
        properties.iter().any(|prop| is_contract_cover(prop, &CHECK_COVER) && is_unsatisfied(prop));
    properties
        .into_iter()
        .filter(|prop| {
            if is_contract_cover(prop, &CHECK_COVER) {
                !has_autoharness_cover && is_unsatisfied(prop)
            } else if is_contract_cover(prop, &PRECONDITION_COVER) {
                !check_unreached && is_unsatisfied(prop)
            } else {
                true
            }
        })
        .collect()
}

/// Whether `prop` is one of the internal covers of a contract check (see
/// [`filter_contract_vacuity_cover`]), which are not user cover properties.
pub fn is_internal_contract_cover(prop: &Property) -> bool {
    is_contract_cover(prop, &CHECK_COVER) || is_contract_cover(prop, &PRECONDITION_COVER)
}

/// Whether `prop` is the internal contract cover `cover`: an internal cover (see
/// [`is_internal_cover`]) with its description, in its function of `kani::internal`
/// (`core::kani::internal` when Kani verifies the standard library). The function alone is not
/// enough: an item of the local crate prints without the crate name, so a user module
/// `crate::kani::internal` has the same path.
fn is_contract_cover(prop: &Property, cover: &ContractCover) -> bool {
    is_internal_cover(prop)
        && prop.description == cover.description
        && prop.property_id.fn_name.as_deref().is_some_and(|name| {
            ["kani::internal::", "core::kani::internal::"]
                .iter()
                .any(|module| name.strip_prefix(module) == Some(cover.function))
        })
}

/// Whether `prop` is a cover of one of Kani's own vacuity checks, which kani-compiler generates
/// with a location that has no file (see `kani::internal_cover`). The location of an ordinary
/// user `kani::cover!` has a file, so a user cover with the same text is not internal. This does
/// not hold against deliberate misuse, such as path remapping to an empty file.
fn is_internal_cover(prop: &Property) -> bool {
    prop.is_cover_property() && prop.source_location.file.as_deref().is_none_or(str::is_empty)
}

/// Whether `prop` is the cover that an automatic harness reaches before it calls the function
/// under test (`cover_function_reached` in kani-compiler's `automatic.rs`). Only automatic
/// harnesses have it.
fn is_autoharness_cover(prop: &Property) -> bool {
    is_internal_cover(prop) && prop.description.starts_with(VACUITY_COVER_DESC)
}

/// Whether no execution satisfies the cover `prop`.
fn is_unsatisfied(prop: &Property) -> bool {
    matches!(prop.status, CheckStatus::Unsatisfiable | CheckStatus::Unreachable)
}

/// Why a harness is vacuous: the reason that one of Kani's internal vacuity covers gives when no
/// execution reaches it (see [vacuity]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vacuity<'a> {
    /// No input that an automatic harness generates reaches `function` (the cover of
    /// `cover_function_reached` in kani-compiler's `automatic.rs`).
    Autoharness { function: &'a str },
    /// A `proof_for_contract` harness reaches the contract check, but no input satisfies the
    /// precondition (the cover of `kani::internal::contract_precondition_holds`).
    PreconditionNeverHolds,
    /// No execution of a `proof_for_contract` harness reaches the contract check (the cover of
    /// `kani::internal::contract_check_mode`).
    CheckNeverReached,
}

/// The vacuity that `prop` reports, if it is one of Kani's internal vacuity covers and no
/// execution satisfies it.
pub fn vacuity(prop: &Property) -> Option<Vacuity<'_>> {
    if !is_unsatisfied(prop) {
        return None;
    }
    if is_autoharness_cover(prop) {
        let function = prop.description.strip_prefix(VACUITY_COVER_DESC)?;
        Some(Vacuity::Autoharness { function })
    } else if is_contract_cover(prop, &PRECONDITION_COVER) {
        Some(Vacuity::PreconditionNeverHolds)
    } else {
        is_contract_cover(prop, &CHECK_COVER).then_some(Vacuity::CheckNeverReached)
    }
}

impl Vacuity<'_> {
    /// The line that reports the vacuous harness.
    pub fn message(self) -> String {
        match self {
            Vacuity::Autoharness { function } => {
                format!("Vacuous harness: no generated input reaches {function}")
            }
            Vacuity::PreconditionNeverHolds => "Vacuous harness: the precondition of the function \
                under verification is never satisfied. No input of the harness satisfies its \
                `requires` clauses, so the contract check checks nothing."
                .to_string(),
            Vacuity::CheckNeverReached => "Vacuous harness: no execution reaches the contract \
                check of the function under verification. A call made while Kani evaluates a \
                contract clause does not check the contract."
                .to_string(),
        }
    }

    /// The reason in the status line of a vacuous `should_panic` harness.
    pub fn should_panic_suffix(self) -> &'static str {
        match self {
            Vacuity::Autoharness { .. } => {
                " (vacuous harness: no generated input reaches the function under test)"
            }
            Vacuity::PreconditionNeverHolds => {
                " (vacuous harness: the precondition of the contract is never satisfied)"
            }
            Vacuity::CheckNeverReached => {
                " (vacuous harness: the contract check was never reached)"
            }
        }
    }

    /// The SARIF rule id and its short description.
    pub fn sarif_rule(self) -> (&'static str, &'static str) {
        match self {
            Vacuity::Autoharness { .. } => {
                ("kani.autoharness.vacuous", "No generated input reaches the function under test")
            }
            Vacuity::PreconditionNeverHolds => (
                "kani.contract.vacuous_precondition",
                "No input satisfies the precondition of the function under verification",
            ),
            Vacuity::CheckNeverReached => (
                "kani.contract.vacuous",
                "No execution reaches the contract check of the function under verification",
            ),
        }
    }
}

/// Determines if there is property with status `FAILURE` and the given description
fn has_check_failure(properties: &Vec<Property>, description: &str) -> bool {
    for prop in properties {
        if prop.status == CheckStatus::Failure && prop.description.contains(description) {
            return true;
        }
    }
    false
}

// Determines if there were unwinding assertion failures in a set of properties
fn has_unwinding_assertion_failures(properties: &Vec<Property>) -> bool {
    has_check_failure(properties, UNWINDING_ASSERT_DESC)
        || has_check_failure(properties, UNWINDING_ASSERT_REC_DESC)
}

/// Replaces the description of all properties from functions with a missing
/// definition.
fn modify_undefined_function_checks(mut properties: Vec<Property>) -> (Vec<Property>, bool) {
    let mut has_unknown_location_checks = false;
    for prop in &mut properties {
        if let Some(function) = &prop.source_location.function
            && prop.description == UNDEFINED_FUNCTION_DESC
        {
            // Missing functions come with mangled names.
            // `demangle` produces the demangled version if it's a mangled name.
            let modified_description = format!(
                "Function `{:#}` with missing definition is unreachable",
                demangle(function)
            );
            prop.description = modified_description;
            if prop.status == CheckStatus::Failure {
                has_unknown_location_checks = true;
            }
        };
    }
    (properties, has_unknown_location_checks)
}

/// Returns a user friendly property description.
///
/// `CBMC_ALT_DESCRIPTIONS` is a hash map where:
///  * The key is a property class.
///  * The value is a vector of pairs. In each of these pairs, the first member
///    is a description used to match (with method `contains`) on the original
///    property. If a match is found, we inspect the second member:
///     * If it's `None`, we replace the original property with the description
///       used to match.
///     * If it's `Some(string)`, we replace the original property with `string`.
///
/// For CBMC checks, this will ensure that check failures do not include any
/// temporary variable in their descriptions.
fn get_readable_description(property: &Property) -> String {
    let original = property.description.clone();
    let class_id = property.property_class();

    let description_alternatives = CBMC_ALT_DESCRIPTIONS.get(&class_id as &str);
    if let Some(alt_descriptions) = description_alternatives {
        for (desc_to_match, opt_desc_to_replace) in alt_descriptions {
            if original.contains(desc_to_match) {
                if let Some(desc_to_replace) = opt_desc_to_replace {
                    return desc_to_replace.to_string();
                } else {
                    return desc_to_match.to_string();
                }
            }
        }
    }
    original
}

/// Performs a pass to update all properties as follows:
///  1. Descriptions are replaced with more readable ones.
///  2. If there were failures that made the verification result unreliable
///     (e.g., a reachable unsupported construct), changes all `SUCCESS` results
///     to `UNDETERMINED`.
///  3. If there weren't such failures, it updates all results with a `SUCCESS`
///     reachability check to `UNREACHABLE`.
fn update_properties_with_reach_status(
    mut properties: Vec<Property>,
    has_fundamental_failures: bool,
) -> Vec<Property> {
    for prop in properties.iter_mut() {
        prop.description = get_readable_description(prop);
        if has_fundamental_failures {
            if prop.status == CheckStatus::Success {
                prop.status = CheckStatus::Undetermined;
            }
        } else if prop.reach.is_some() && prop.reach.unwrap() == CheckStatus::Success {
            let description = &prop.description;
            assert!(
                prop.status == CheckStatus::Success,
                "** ERROR: Expecting the unreachable property \"{description}\" to have a status of \"SUCCESS\""
            );
            prop.status = CheckStatus::Unreachable
        }
    }
    properties
}

/// Update the results of `code_coverage` (NOT `cover`) properties.
/// - `SUCCESS` -> `UNCOVERED`
/// - `FAILURE` -> `COVERED`
///
/// Note that these statuses are intermediate statuses that aren't reported to
/// users but rather internally consumed and reported finally as `PARTIAL`, `FULL`
/// or `NONE` based on aggregated line coverage results.
fn update_results_of_code_covererage_checks(mut properties: Vec<Property>) -> Vec<Property> {
    for prop in properties.iter_mut() {
        if prop.is_code_coverage_property() {
            prop.status = match prop.status {
                CheckStatus::Success => CheckStatus::Uncovered,
                CheckStatus::Failure => CheckStatus::Covered,
                _ => unreachable!(
                    "status for coverage checks should be either `SUCCESS` or `FAILURE` prior to postprocessing"
                ),
            };
        }
    }
    properties
}

/// Update the results of cover properties.
/// We encode cover(cond) as assert(!cond), so if the assertion
/// fails, then the cover property is satisfied and vice versa:
/// - SUCCESS -> UNSATISFIABLE
/// - FAILURE -> SATISFIED
///
/// Note that if the cover property was unreachable, its status at this point
/// will be `CheckStatus::Unreachable` and not `CheckStatus::Success` since
/// `update_properties_with_reach_status` is called beforehand
fn update_results_of_cover_checks(mut properties: Vec<Property>) -> Vec<Property> {
    for prop in properties.iter_mut() {
        if prop.is_cover_property() {
            if prop.status == CheckStatus::Success {
                prop.status = CheckStatus::Unsatisfiable;
            } else if prop.status == CheckStatus::Failure {
                prop.status = CheckStatus::Satisfied;
            }
        }
    }
    properties
}
/// Some Kani-generated asserts have a unique ID in their description of the form:
/// ```text
/// [KANI_CHECK_ID_<crate-fn-name>_<index>]
/// ```
/// e.g.:
/// ```text
/// [KANI_CHECK_ID_foo.6875c808::foo_0] assertion failed: x % 2 == 0
/// ```
/// This function removes those IDs from the property's description so that
/// they're not shown to the user. The removal of the IDs should only be done
/// after all ID-based post-processing is done.
fn remove_check_ids_from_description(mut properties: Vec<Property>) -> Vec<Property> {
    let check_id_pat = Regex::new(r"\[KANI_CHECK_ID_([^\]]*)\] ").unwrap();
    for prop in properties.iter_mut() {
        prop.description = check_id_pat.replace(&prop.description, "").to_string();
    }
    properties
}

/// Partitions `properties` into reachability checks (identified by the
/// "reachability_check" property class) and non-reachability checks
fn filter_reach_checks(properties: Vec<Property>) -> (Vec<Property>, Vec<Property>) {
    let (reach_checks, other_checks): (Vec<_>, Vec<_>) =
        properties.into_iter().partition(|prop| prop.property_class() == "reachability_check");
    (other_checks, reach_checks)
}

/// Filters out Kani-generated sanity checks with a `SUCCESS` status
fn filter_sanity_checks(properties: Vec<Property>) -> Vec<Property> {
    properties
        .into_iter()
        .filter(|prop| {
            !(prop.property_class() == "sanity_check" && prop.status == CheckStatus::Success)
        })
        .collect()
}

/// Filters out properties related to extra pointer checks
///
/// Our support for primitives and overflow pointer checks is unstable and
/// can result in lots of spurious failures. By default, we filter them out.
fn filter_ptr_checks(properties: Vec<Property>) -> Vec<Property> {
    properties
        .into_iter()
        .filter(|prop| {
            !prop.property_class().contains("pointer_arithmetic")
                && !prop.property_class().contains("pointer_primitives")
        })
        .collect()
}

/// When assertion reachability checks are turned on, Kani prefixes each
/// assert's description with an ID of the following form:
/// ```text
/// [KANI_CHECK_ID_<crate-name>_<index-of-check>]
/// ```
/// e.g.:
/// ```text
/// [KANI_CHECK_ID_foo.6875c808::foo_0] assertion failed: x % 2 == 0
/// ```
/// In addition, the description of each reachability check that it generates
/// includes the ID of the assert for which we want to check its reachability.
/// The description of a reachability check uses the following template:
/// ```text
/// <ID of original assert>
/// ```
/// e.g.:
/// ```text
/// KANI_CHECK_ID_foo.6875c808::foo_0
/// ```
/// This function first collects all data from reachability checks. Then,
/// it updates the reachability status for all properties accordingly.
fn annotate_properties_with_reach_results(
    mut properties: Vec<Property>,
    reach_checks: Vec<Property>,
) -> Vec<Property> {
    let mut reach_map: HashMap<String, Vec<CheckStatus>> = HashMap::new();
    let reach_desc_pat = Regex::new("KANI_CHECK_ID_.*_([0-9])*").unwrap();
    // Collect data (ID, status) from reachability checks
    for reach_check in reach_checks {
        let description = reach_check.description;
        // Capture the ID in the reachability check
        let check_id =
            reach_desc_pat.captures(description.as_str()).unwrap().get(0).unwrap().as_str();
        let check_id_str = format!("[{check_id}]");
        // Get the status and insert into `reach_map`
        let status = reach_check.status;
        reach_map.entry(check_id_str).or_default().push(status);
    }

    let check_marker_pat = Regex::new(r"\[KANI_CHECK_ID_([^\]]*)\]").unwrap();
    for prop in properties.iter_mut() {
        let description = &prop.description;
        if check_marker_pat.is_match(description) {
            // Capture the ID in the property
            let prop_match_id =
                check_marker_pat.captures(description.as_str()).unwrap().get(0).unwrap().as_str();
            // Get the status associated to the ID we captured
            let reach_status_opt = reach_map.get(prop_match_id);
            // Update the reachability status of the property
            if let Some(reach_status) = reach_status_opt {
                for status in reach_status {
                    // Report if any copy of `prop` is not success.
                    if prop.reach.is_none()
                        || prop.reach.unwrap() == CheckStatus::Satisfied
                        || prop.reach.unwrap() == CheckStatus::Success
                    {
                        prop.reach = Some(*status);
                    }
                }
            }
        }
    }
    properties
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cbmc_output_parser::json_ui_fixtures::{compare_fixture, json_ui_fixture};
    use crate::cbmc_output_parser::{PropertyId, SourceLocation};

    /// A cover in the function `fn_name`, in the file `file`, which kani-compiler leaves out for
    /// its internal covers.
    fn cover_in(
        file: Option<&str>,
        fn_name: &str,
        description: &str,
        status: CheckStatus,
    ) -> Property {
        Property {
            description: description.to_string(),
            property_id: PropertyId {
                fn_name: Some(fn_name.to_string()),
                class: "cover".to_string(),
                id: 1,
            },
            source_location: SourceLocation {
                file: file.map(str::to_string),
                line: Some("3".to_string()),
                column: None,
                function: Some(fn_name.to_string()),
            },
            status,
            reach: None,
            trace: None,
        }
    }

    fn cover(fn_name: &str, description: &str, status: CheckStatus) -> Property {
        cover_in(None, fn_name, description, status)
    }

    /// Only the internal cover of an automatic harness, whose location has no file, is
    /// recognized as such. A user cover with its text is a user cover, and it does not hide the
    /// vacuity of a contract harness.
    #[test]
    fn autoharness_cover_needs_its_marker() {
        let text = format!("{VACUITY_COVER_DESC}`f`");
        let unsat = CheckStatus::Unsatisfiable;
        for file in [None, Some("")] {
            let internal = cover_in(file, "kani::internal::automatic_harness", &text, unsat);
            assert!(is_autoharness_cover(&internal));
            assert!(matches!(vacuity(&internal), Some(Vacuity::Autoharness { .. })));
        }
        let user = cover_in(Some("src/lib.rs"), "my_harness", &text, unsat);
        assert!(!is_autoharness_cover(&user));
        assert!(vacuity(&user).is_none());
        let check =
            cover("kani::internal::contract_check_mode", CONTRACT_VACUITY_COVER_DESC, unsat);
        let user_sat = cover_in(Some("src/lib.rs"), "my_harness", &text, CheckStatus::Satisfied);
        let kept = filter_contract_vacuity_cover(vec![user_sat.clone(), check.clone()]);
        assert_eq!(kept, vec![user_sat, check]);
    }

    /// The internal contract covers are recognized by their description and their function. A
    /// user cover with the same description is a user cover: it is counted, it is not removed,
    /// and it does not make the harness vacuous.
    #[test]
    fn internal_contract_covers_need_their_function() {
        let unsat = CheckStatus::Unsatisfiable;
        for (function, description) in [
            ("contract_check_mode", CONTRACT_VACUITY_COVER_DESC),
            ("contract_precondition_holds", CONTRACT_PRECONDITION_COVER_DESC),
        ] {
            for module in ["kani::internal::", "core::kani::internal::"] {
                let internal = cover(&format!("{module}{function}"), description, unsat);
                assert!(is_internal_contract_cover(&internal));
                assert!(vacuity(&internal).is_some());
            }
            let user = cover("my_harness", description, unsat);
            assert!(!is_internal_contract_cover(&user));
            assert!(vacuity(&user).is_none());
            let other = cover("my::kani::internal::contract_check_mode", description, unsat);
            assert!(!is_internal_contract_cover(&other));
            // A user module `crate::kani::internal` prints like the real one, but its cover has
            // a file.
            let local = cover_in(
                Some("src/lib.rs"),
                &format!("kani::internal::{function}"),
                description,
                unsat,
            );
            assert!(!is_internal_contract_cover(&local));
            assert!(vacuity(&local).is_none());
        }
        let user = cover("my_harness", CONTRACT_VACUITY_COVER_DESC, CheckStatus::Satisfied);
        assert_eq!(filter_contract_vacuity_cover(vec![user.clone()]), vec![user.clone()]);
        let result = format_result(
            &vec![user],
            VerificationStatus::Success,
            false,
            FailedProperties::None,
            false,
        );
        assert!(result.contains("1 of 1 cover properties satisfied"), "{result}");
    }

    #[test]
    fn streamed_fixture_preserves_live_message_order() {
        let bytes = json_ui_fixture(1, 1);
        for format in [OutputFormat::Regular, OutputFormat::Terse] {
            let [buffered, streamed] = compare_fixture(&bytes, 10).map(|output| {
                output
                    .processed_items
                    .into_iter()
                    .filter(|item| !item.must_be_skipped())
                    .map(|item| process_item(item, false))
                    .filter_map(|item| format_item(&item, &format))
                    .collect::<Vec<_>>()
            });
            assert_eq!(streamed, buffered);
            if matches!(format, OutputFormat::Regular) {
                assert_eq!(streamed, ["CBMC fixture", "warning before", "warning after"]);
            } else {
                assert!(streamed.is_empty());
            }
        }
    }
}
