// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Module for parsing concrete values from CBMC output traces,
//! generating concrete playback unit tests, and adding them to the user's source code.

use crate::args::ConcretePlaybackMode;
use crate::call_cbmc::VerificationResult;
use crate::cbmc_output_parser::Property;
use crate::project::Project;
use crate::session::KaniSession;
use anyhow::{Context, Result};
use concrete_vals_extractor::{ConcreteItem, PrimitiveConcreteVal, extract_harness_values};
use kani_metadata::{HarnessKind, HarnessMetadata};
use std::collections::hash_map::DefaultHasher;
use std::ffi::OsString;
use std::fs::{File, read_to_string};
use std::hash::{Hash, Hasher};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::Command;
use tempfile::NamedTempFile;

impl KaniSession {
    /// The main driver for generating concrete playback unit tests and adding them to source code.
    pub fn gen_and_add_concrete_playback(
        &self,
        project: &Project,
        harness: &HarnessMetadata,
        verification_result: &mut VerificationResult,
    ) -> Result<()> {
        let playback_mode = match self.args.concrete_playback {
            Some(playback_mode) => playback_mode,
            None => return Ok(()),
        };

        if let Ok(result_items) = &verification_result.results {
            let harness_values = extract_harness_values(result_items);

            if harness_values.is_empty() {
                println!(
                    "WARNING: Kani could not produce a concrete playback for `{}` because there \
                    were no failing panic checks or satisfiable cover statements.",
                    harness.pretty_name
                )
            } else {
                let mut unit_tests: Vec<UnitTest> = harness_values
                    .iter()
                    .map(|(prop, concrete_items)| {
                        let pretty_name = harness.get_harness_name_unqualified();
                        format_unit_test(pretty_name, concrete_items, gen_test_doc(harness, prop))
                    })
                    .collect();
                unit_tests.dedup_by(|a, b| a.name == b.name);
                match playback_mode {
                    ConcretePlaybackMode::Print => {
                        for generated_unit_test in unit_tests.iter() {
                            println!(
                                "Concrete playback unit test for `{}`:\n```\n{}\n```",
                                harness.pretty_name,
                                generated_unit_test.code.join("\n")
                            );
                        }

                        if !unit_tests.is_empty() {
                            println!(
                                "INFO: To automatically add the concrete playback unit test(s) to the \
                                 src code, run Kani with `--concrete-playback=inplace`.",
                            );
                        }
                    }
                    ConcretePlaybackMode::InPlace => {
                        if !self.args.common_args.quiet && !unit_tests.is_empty() {
                            println!(
                                "INFO: Now modifying the source code to include the concrete playback unit test:{}.",
                                unit_tests
                                    .iter()
                                    .map(|generated_unit_test| format!(
                                        "\n  - {}",
                                        generated_unit_test.name
                                    ))
                                    .collect::<Vec<String>>()
                                    .join("")
                            );
                        }
                        let source_file = project.harness_source_file(harness);
                        self.modify_src_code(&source_file, harness.original_end_line, unit_tests)
                            .with_context(|| {
                            format!(
                                "Failed to modify source code for the file `{}`",
                                source_file.display()
                            )
                        })?;
                    }
                }
                verification_result.generated_concrete_test = true;
            }
        }
        Ok(())
    }

    /// Add the unit test to the user's source code, format it, and short circuit if code already present.
    fn modify_src_code(
        &self,
        src_path: &Path,
        proof_harness_end_line: usize,
        unit_tests: Vec<UnitTest>,
    ) -> Result<()> {
        // compute range to run rustfmt on.
        let concrete_playback_num_lines: usize =
            unit_tests.iter().map(|unit_test| unit_test.code.len()).sum();

        let is_new_injection =
            self.add_tests_inplace(src_path, proof_harness_end_line, unit_tests)?;

        if is_new_injection {
            let unit_test_start_line = proof_harness_end_line + 1;
            let unit_test_end_line = unit_test_start_line + concrete_playback_num_lines - 1;
            let (path, file_name) = extract_parent_dir_and_src_file(src_path)?;
            let file_line_ranges = vec![FileLineRange {
                file: file_name,
                line_range: Some((unit_test_start_line, unit_test_end_line)),
            }];
            self.run_rustfmt(&file_line_ranges, Some(&path))
                .unwrap_or_else(|err| println!("WARNING: {err}"));
        }

        Ok(())
    }

    /// Writes the new source code to a user's source file using a tempfile as the means.
    /// Returns whether new unit test was injected.
    fn add_tests_inplace(
        &self,
        source_path: &Path,
        proof_harness_end_line: usize,
        mut unit_tests: Vec<UnitTest>,
    ) -> Result<bool> {
        // Read from source
        let source_file = File::open(source_path)?;
        let source_reader = BufReader::new(source_file);
        let source_string = read_to_string(source_path)?;

        // filter out existing harnesses.
        unit_tests.retain(|unit_test| {
            if source_string.contains(&unit_test.name) {
                if !self.args.common_args.quiet {
                    println!(
                        "Concrete playback unit test `{}/{}` already found in source code, so skipping modification.",
                        source_path.display(),
                        unit_test.name,
                    );
                }

                false
            } else {
                true
            }
        });

        // Create temp file
        if !unit_tests.is_empty() {
            let source_basedir = source_path.parent().unwrap_or(Path::new("."));
            let mut temp_file = NamedTempFile::with_prefix_in("concrete_playback", source_basedir)?;
            let mut curr_line_num = 0;

            // Use a buffered reader/writer to generate the unit test line by line
            for line in source_reader.lines().map_while(Result::ok) {
                curr_line_num += 1;
                writeln!(temp_file, "{line}")?;
                if curr_line_num == proof_harness_end_line {
                    for unit_test in unit_tests.iter() {
                        // Write an empty line before the unit test.
                        writeln!(temp_file)?;

                        for unit_test_line in unit_test.code.iter() {
                            curr_line_num += 1;
                            writeln!(temp_file, "{unit_test_line}")?;
                        }
                    }
                }
            }

            // Renames are usually atomic, so we won't corrupt the user's source file during a
            // crash; but first flush all updates to disk, which persist wouldn't take care of.
            temp_file.as_file().sync_all()?;
            temp_file.persist(source_path)?;
        }

        Ok(!unit_tests.is_empty())
    }

    /// Run rustfmt on the given src file, and optionally on only the specific lines.
    fn run_rustfmt(
        &self,
        file_line_ranges: &[FileLineRange],
        current_dir_opt: Option<&str>,
    ) -> Result<()> {
        let mut cmd = Command::new("rustfmt");
        let mut args: Vec<OsString> = Vec::new();

        // Deal with file line ranges.
        let mut line_range_dicts: Vec<String> = Vec::new();
        for file_line_range in file_line_ranges {
            if let Some((start_line, end_line)) = file_line_range.line_range {
                let src_file = &file_line_range.file;
                let line_range_dict =
                    format!("{{\"file\":\"{src_file}\",\"range\":[{start_line},{end_line}]}}");
                line_range_dicts.push(line_range_dict);
            }
        }
        if !line_range_dicts.is_empty() {
            // `--file-lines` arg is currently unstable.
            args.push("--unstable-features".into());
            args.push("--file-lines".into());
            let line_range_dicts_combined = format!("[{}]", line_range_dicts.join(","));
            args.push(line_range_dicts_combined.into());
        }

        for file_line_range in file_line_ranges {
            args.push((&file_line_range.file).into());
        }

        cmd.args(args);

        if let Some(current_dir) = current_dir_opt {
            cmd.current_dir(current_dir);
        }

        if self.args.common_args.quiet {
            self.run_suppress(cmd).context("Failed to rustfmt modified source code.")?;
        } else {
            self.run_terminal(cmd).context("Failed to rustfmt modified source code")?;
        }
        Ok(())
    }
}

fn gen_test_doc(harness: &HarnessMetadata, property: &Property) -> String {
    let mut doc_str = match &harness.attributes.kind {
        HarnessKind::Proof => {
            format!("/// Test generated for harness `{}` \n", harness.pretty_name)
        }
        HarnessKind::ProofForContract { target_fn } => {
            format!(
                "/// Test generated for harness `{}` that checks contract for `{target_fn}`\n",
                harness.pretty_name
            )
        }
        HarnessKind::Test => {
            unreachable!("Concrete playback for tests is not supported")
        }
    };
    doc_str.push_str("///\n");
    doc_str.push_str(&format!(
        "/// Check for `{}`: \"{}\"\n",
        property.property_class(),
        property.description
    ));
    if !harness.attributes.stubs.is_empty() {
        doc_str.push_str(
            r#"///
/// # Warning
///
/// Concrete playback tests combined with stubs or contracts is highly
/// experimental, and subject to change.
///
/// The original harness has stubs which are not applied to this test.
/// This may cause a mismatch of non-deterministic values if the stub
/// creates any non-deterministic value.
/// The execution path may also differ, which can be used to refine the stub
/// logic.
"#,
        );
    }
    doc_str
}

/// Generate a formatted unit test from a list of concrete values.
fn format_unit_test(
    harness_name: &str,
    concrete_items: &[ConcreteItem],
    doc_str: String,
) -> UnitTest {
    // Hash the concrete values along with the proof harness name.
    let mut hasher = DefaultHasher::new();
    harness_name.hash(&mut hasher);
    concrete_items.hash(&mut hasher);
    let hash = hasher.finish();
    let func_name = format!("kani_concrete_playback_{harness_name}_{hash}");

    let func_before_concrete_vals = [
        doc_str,
        "#[test]".to_string(),
        format!("fn {func_name}() {{"),
        format!("{:<4}let concrete_vals: Vec<Vec<u8>> = vec![", " "),
    ]
    .into_iter();
    let formatted_concrete_items = format_concrete_items(concrete_items);
    let func_after_concrete_vals = [
        format!("{:<4}];", " "),
        format!("{:<4}kani::concrete_playback_run(concrete_vals, {harness_name});", " "),
        "}".to_string(),
    ]
    .into_iter();

    let full_func: Vec<_> = func_before_concrete_vals
        .chain(formatted_concrete_items)
        .chain(func_after_concrete_vals)
        .collect();

    UnitTest { code: full_func, name: func_name }
}

/// Format concrete items as strings--these make up the body of the concrete test.
fn format_concrete_items(concrete_items: &[ConcreteItem]) -> impl Iterator<Item = String> + '_ {
    // Note that ConcreteItem::Arrays are flattened, e.g., given: concrete_items = [ConcreteItem::Array(val1, val2), ConcreteItem::Primitive(val3)],
    // we output the formatted strings for val1, val2, and val3, with no grouping of val1 and val2 in an outer vector.
    // library::concrete_playback::any_raw_array relies on this formatting assumption.
    // This is not a fundamental limitation -- we could group the byte arrays for an array in an outer vector,
    // but that could cause confusion if we don't group byte arrays for other types, e.g., a struct with multiple fields.
    // So, we leave it flattened for now.
    // See the tracking issue for improving this output format at https://github.com/model-checking/kani/issues/1527.
    concrete_items.iter().flat_map(|item| match item {
        ConcreteItem::Array(vals) => format_concrete_vals(vals),
        ConcreteItem::Primitive(val) => format_concrete_vals(std::slice::from_ref(val)),
    })
}

/// Format an initializer expression for a number of concrete values.
/// Each byte vector has a comment above it with its interpreted value, i.e., its decimal representation.
fn format_concrete_vals(
    concrete_vals: &[PrimitiveConcreteVal],
) -> impl Iterator<Item = String> + '_ {
    /*
    Given a number of byte vectors, format them as:
    // interp_concrete_val_1
    vec![concrete_val_1],
    // interp_concrete_val_2
    vec![concrete_val_2], ...
    */
    concrete_vals.iter().flat_map(|concrete_val| {
        [
            format!("{:<8}// {}", " ", concrete_val.interp_val),
            format!("{:<8}vec!{:?},", " ", concrete_val.byte_arr),
        ]
    })
}

/// Suppose `src_path` was `/path/to/file.txt`. This function extracts this into `/path/to` and `file.txt`.
fn extract_parent_dir_and_src_file(src_path: &Path) -> Result<(String, String)> {
    let parent_dir_as_path = src_path.parent().unwrap();
    let parent_dir = parent_dir_as_path.to_string_lossy().to_string();
    let src_file_name_as_osstr = src_path.file_name();
    let src_file = src_file_name_as_osstr.unwrap().to_string_lossy().to_string();
    Ok((parent_dir, src_file))
}

struct FileLineRange {
    file: String,
    line_range: Option<(usize, usize)>,
}

struct UnitTest {
    code: Vec<String>,
    name: String,
}

/// Extract concrete values from the CBMC output processed items.
/// Note: we extract items that roughly look like the following:
/// ```json
/// ...
/// { "result": [
///     ...,
///     { "description": "assertion failed: x", "status": "FAILURE", "trace": [
///         ...,
///         { "assignmentType": "variable", "lhs": "goto_symex$$return_value...",
///           "sourceLocation": { "function": "kani::any_raw_internal::<u8, 1_usize>" },
///           "stepType": "assignment", "value": { "binary": "00000001", "data": "101", "width": 8 } }
///         ..., ] }
///     ..., ] }
/// ```
mod concrete_vals_extractor {
    use crate::cbmc_output_parser::{CheckStatus, Property, TraceItem, TraceValue};

    #[derive(Hash)]
    pub enum ConcreteItem {
        Primitive(PrimitiveConcreteVal),
        Array(Vec<PrimitiveConcreteVal>),
    }

    /// Represents the concrete value of a primitive type--its byte representation and the intepreted value.
    /// E.g., a u16 with decimal value 65280 would be PrimitiveConcreteVal { byte_arr: vec![0, 255], interp_val: "65280" }.
    #[derive(Hash)]
    pub struct PrimitiveConcreteVal {
        pub byte_arr: Vec<u8>,
        pub interp_val: String,
    }

    /// Extract a set of concrete values that trigger one assertion
    /// failure. Each element of the outer vector corresponds to
    /// inputs triggering one assertion failure or cover statement.
    pub fn extract_harness_values(
        result_items: &[Property],
    ) -> Vec<(&Property, Vec<ConcreteItem>)> {
        result_items
            .iter()
            .filter(|prop| {
                (prop.property_class() != "unwind" && prop.status == CheckStatus::Failure)
                    || (prop.property_class() == "cover" && prop.status == CheckStatus::Satisfied)
            })
            .map(|property| {
                // Extract values for each assertion that has failed.
                let trace = property
                    .trace
                    .as_ref()
                    .unwrap_or_else(|| panic!("Missing trace for {}", property.property_name()));
                let concrete_items: Vec<ConcreteItem> =
                    trace.iter().filter_map(&extract_from_trace_item).collect();

                (property, concrete_items)
            })
            .collect()
    }

    /// Extracts individual bytes from a TraceValue for a primitive type
    /// to produce a PrimitiveConcreteVal representing that value.
    fn extract_primitive_value(value: &TraceValue) -> Option<PrimitiveConcreteVal> {
        assert!(
            value.elements.is_none(),
            "Expected no array elements for primitive value, but found: {:?}",
            value.elements
        );
        let (Some(width_u64), Some(bit_concrete_val), Some(interp_concrete_val)) =
            (value.width, &value.binary, &value.data)
        else {
            return None;
        };

        let declared_width = width_u64 as usize;
        let actual_width = bit_concrete_val.len();
        assert_eq!(
            declared_width, actual_width,
            "Declared width of {declared_width} doesn't equal actual width of {actual_width}"
        );
        let mut next_num: Vec<u8> = Vec::new();

        // Reverse because of endianess of CBMC trace.
        for i in (0..declared_width).step_by(8).rev() {
            let str_chunk = &bit_concrete_val[i..i + 8];
            let str_chunk_len = str_chunk.len();
            assert_eq!(
                str_chunk_len, 8,
                "Tried to read a chunk of 8 bits of actually read {str_chunk_len} bits"
            );
            let next_byte = u8::from_str_radix(str_chunk, 2).unwrap_or_else(|_| {
                panic!("Couldn't convert the string chunk `{str_chunk}` to u8")
            });
            next_num.push(next_byte);
        }

        // In ARM64 Linux, CBMC will produce a character instead of a number for
        // interpreted values because the char type is unsigned in that platform.
        // For example, for the value `101` it will produce `'e'` instead of `101`.
        // To correct this, we check if the value starts and ends with `'`, and
        // convert the character into its ASCII value in that case.
        let interp_val = {
            let interp_val_str = interp_concrete_val.to_string();
            if interp_val_str.starts_with('\'') && interp_val_str.ends_with('\'') {
                let interp_num = interp_val_str.chars().nth(1).unwrap() as u8;
                interp_num.to_string()
            } else {
                interp_val_str
            }
        };

        Some(PrimitiveConcreteVal { byte_arr: next_num, interp_val })
    }

    /// Extracts individual bytes from a TraceItem corresponding to a kani::any() call
    /// and returns a ConcreteItem representing it.
    fn extract_from_trace_item(trace_item: &TraceItem) -> Option<ConcreteItem> {
        let (Some(lhs), Some(source_location), Some(value)) =
            (&trace_item.lhs, &trace_item.source_location, &trace_item.value)
        else {
            return None;
        };

        let Some(func) = &source_location.function else {
            return None;
        };

        if !(trace_item.step_type == "assignment"
            && lhs.starts_with("goto_symex$$return_value")
            && func.starts_with("kani::any_raw_"))
        {
            return None;
        }

        if let Some(array_elements) = &value.elements {
            let concrete_vals = array_elements
                .iter()
                .map(|array_value| {
                    let element_val = extract_primitive_value(&array_value.value);
                    if let Some(val) = element_val {
                        val
                    } else {
                        // We expect that if we have an array, every value in the array is representable as a primitive type.
                        // To avoid generating a test with a malformed (i.e., too short) array, we panic instead of returning None
                        // if converting an element fails.
                        panic!("Couldn't extract concrete value from {array_value:?}");
                    }
                })
                .collect::<Vec<_>>();
            return Some(ConcreteItem::Array(concrete_vals));
        // At time of writing, if the array length is <= 64, CBMC's trace will include TraceItems for each primitive value of the array,
        // as well as the `elements` field with the entire array (for arrays length > 65, it just has `elements`).
        // So, filter out any instance of any_raw_array to avoid generating duplicate values for the primitive values that are separate from `elements`.
        } else if !func.starts_with("kani::any_raw_array") {
            let concrete_val = extract_primitive_value(value);
            return concrete_val.map(ConcreteItem::Primitive);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::concrete_vals_extractor::*;
    use super::*;
    use crate::cbmc_output_parser::{
        CheckStatus, Property, PropertyId, SourceLocation, TraceArrayValue, TraceData, TraceItem,
        TraceValue,
    };

    #[test]
    fn streamed_fixture_preserves_playback_values_and_order() {
        use crate::args::OutputFormat;
        use crate::call_cbmc::tests::fixture_verification;
        use crate::cbmc_output_parser::json_ui_fixtures::{compare_fixture, json_ui_fixture};

        let bytes = json_ui_fixture(1, 2);
        let [buffered, streamed] = compare_fixture(&bytes, 10).map(|output| {
            let result = fixture_verification(output, &OutputFormat::Regular);
            let properties = result.results.unwrap();
            extract_harness_values(&properties)
                .into_iter()
                .map(|(property, items)| {
                    let lines: Vec<_> = format_concrete_items(&items).collect();
                    (property.property_id.to_cbmc_id(), lines)
                })
                .collect::<Vec<_>>()
        });
        assert_eq!(streamed, buffered);
        assert_eq!(streamed.len(), 2);
        assert_eq!(streamed[0].0, "check.assertion.999");
        assert_eq!(streamed[1].0, "check.cover.1");
        assert_eq!(streamed[0].1.iter().filter(|line| line.trim() == "vec![42],").count(), 2);
        assert_eq!(streamed[1].1.iter().filter(|line| line.trim() == "vec![1],").count(), 1);
    }

    /// util function for unit tests taht generates the rustfmt args used for formatting specific lines inside specific files.
    /// note - adding this within the test mod because it gives a lint warning without it.
    fn rustfmt_args(file_line_ranges: &[FileLineRange]) -> Vec<OsString> {
        let mut args: Vec<OsString> = Vec::new();
        let mut line_range_dicts: Vec<String> = Vec::new();
        for file_line_range in file_line_ranges {
            if let Some((start_line, end_line)) = file_line_range.line_range {
                let src_file = &file_line_range.file;
                let line_range_dict =
                    format!("{{\"file\":\"{src_file}\",\"range\":[{start_line},{end_line}]}}");
                line_range_dicts.push(line_range_dict);
            }
        }
        if !line_range_dicts.is_empty() {
            // `--file-lines` arg is currently unstable.
            args.push("--unstable-features".into());
            args.push("--file-lines".into());
            let line_range_dicts_combined = format!("[{}]", line_range_dicts.join(","));
            args.push(line_range_dicts_combined.into());
        }
        for file_line_range in file_line_ranges {
            args.push((&file_line_range.file).into());
        }
        args
    }

    #[test]
    fn format_zero_concrete_vals() {
        let concrete_vals: [PrimitiveConcreteVal; 0] = [];
        let actual: Vec<_> = format_concrete_vals(&concrete_vals).collect();
        let expected: Vec<String> = Vec::new();
        assert_eq!(actual, expected);
    }

    /// Check that the generated unit tests have the right formatting and indentation
    #[test]
    fn format_two_concrete_vals() {
        let concrete_vals = [
            PrimitiveConcreteVal { byte_arr: vec![0, 0], interp_val: "0".to_string() },
            PrimitiveConcreteVal {
                byte_arr: vec![0, 0, 0, 0, 0, 0, 0, 0],
                interp_val: "0l".to_string(),
            },
        ];
        let actual: Vec<_> = format_concrete_vals(&concrete_vals).collect();
        let expected = vec![
            format!("{:<8}// 0", " "),
            format!("{:<8}vec![0, 0],", " "),
            format!("{:<8}// 0l", " "),
            format!("{:<8}vec![0, 0, 0, 0, 0, 0, 0, 0],", " "),
        ];
        assert_eq!(actual, expected);
    }

    struct SplitUnitTestName {
        before_hash: String,
        hash: String,
    }

    /// Unit test names are formatted as "kani_concrete_playback_{harness_name}_{hash}".
    /// This function splits the name into "kani_concrete_playback_{harness_name}" and "{hash}".
    fn split_unit_test_name(unit_test_name: &str) -> SplitUnitTestName {
        let underscore_locs: Vec<_> = unit_test_name.match_indices('_').collect();
        let last_underscore_idx = underscore_locs.last().unwrap().0;
        SplitUnitTestName {
            before_hash: unit_test_name[..last_underscore_idx].to_string(),
            hash: unit_test_name[last_underscore_idx + 1..].to_string(),
        }
    }

    /// Since hashes can not be relied on in tests, this compares all parts of a unit test except the hash.
    #[test]
    fn format_unit_test_full_func() {
        let doc_str = "/// Test documentation";
        let harness_name = "test_proof_harness";
        let concrete_vals = [ConcreteItem::Primitive(PrimitiveConcreteVal {
            byte_arr: vec![0, 0],
            interp_val: "0".to_string(),
        })];
        let unit_test = format_unit_test(harness_name, &concrete_vals, doc_str.to_string());
        let full_func = unit_test.code;
        let split_unit_test_name = split_unit_test_name(&unit_test.name);
        let expected_after_func_name = vec![
            format!("{:<4}let concrete_vals: Vec<Vec<u8>> = vec![", " "),
            format!("{:<8}// 0", " "),
            format!("{:<8}vec![0, 0],", " "),
            format!("{:<4}];", " "),
            format!("{:<4}kani::concrete_playback_run(concrete_vals, {harness_name});", " "),
            "}".to_string(),
        ];

        assert_eq!(full_func[0], doc_str);
        assert_eq!(full_func[1], "#[test]");
        assert_eq!(
            split_unit_test_name.before_hash,
            format!("kani_concrete_playback_{harness_name}")
        );
        assert_eq!(full_func[2], format!("fn {}() {{", unit_test.name));
        assert_eq!(full_func[3..], expected_after_func_name);
    }

    /// Generates a unit test and returns its hash.
    fn extract_hash_from_unit_test(harness_name: &str, concrete_items: &[ConcreteItem]) -> String {
        let unit_test = format_unit_test(
            harness_name,
            concrete_items,
            "/// Harness created for unit test".to_string(),
        );
        split_unit_test_name(&unit_test.name).hash
    }

    /// Two hashes should not be the same if either the harness_name or the concrete_vals changes.
    #[test]
    fn check_hashes_are_unique() {
        let harness_name_1 = "test_proof_harness1";
        let harness_name_2 = "test_proof_harness2";
        let concrete_items_1 = [
            ConcreteItem::Primitive(PrimitiveConcreteVal {
                byte_arr: vec![0, 0],
                interp_val: "0".to_string(),
            }),
            ConcreteItem::Array(vec![PrimitiveConcreteVal {
                byte_arr: vec![0, 0],
                interp_val: "0".to_string(),
            }]),
        ];
        let concrete_items_2 = [ConcreteItem::Primitive(PrimitiveConcreteVal {
            byte_arr: vec![1, 0],
            interp_val: "0".to_string(),
        })];
        let concrete_items_3 = [
            ConcreteItem::Array(vec![PrimitiveConcreteVal {
                byte_arr: vec![0, 0],
                interp_val: "0".to_string(),
            }]),
            ConcreteItem::Primitive(PrimitiveConcreteVal {
                byte_arr: vec![0, 0],
                interp_val: "1".to_string(),
            }),
            ConcreteItem::Array(vec![
                PrimitiveConcreteVal { byte_arr: vec![0, 0], interp_val: "0".to_string() },
                PrimitiveConcreteVal { byte_arr: vec![1, 0], interp_val: "0".to_string() },
                PrimitiveConcreteVal { byte_arr: vec![1, 0, 255], interp_val: "0".to_string() },
            ]),
        ];

        let hash_base = extract_hash_from_unit_test(harness_name_1, &concrete_items_1);
        let hash_diff_harness_name = extract_hash_from_unit_test(harness_name_2, &concrete_items_1);
        let hash_diff_concrete_byte =
            extract_hash_from_unit_test(harness_name_1, &concrete_items_2);
        let hash_diff_interp_val = extract_hash_from_unit_test(harness_name_1, &concrete_items_3);

        assert_ne!(hash_base, hash_diff_harness_name);
        assert_ne!(hash_base, hash_diff_concrete_byte);
        assert_ne!(hash_base, hash_diff_interp_val);
    }

    #[test]
    fn check_rustfmt_args_no_line_ranges() {
        let file_line_ranges = [FileLineRange { file: "file1".to_string(), line_range: None }];
        let args = rustfmt_args(&file_line_ranges);
        let expected: Vec<OsString> = vec!["file1".into()];
        assert_eq!(args, expected);
    }

    #[test]
    fn check_rustfmt_args_some_line_ranges() {
        let file_line_ranges = [
            FileLineRange { file: "file1".to_string(), line_range: None },
            FileLineRange { file: "path/to/file2".to_string(), line_range: Some((1, 3)) },
        ];
        let args = rustfmt_args(&file_line_ranges);
        let expected: Vec<OsString> = [
            "--unstable-features",
            "--file-lines",
            "[{\"file\":\"path/to/file2\",\"range\":[1,3]}]",
            "file1",
            "path/to/file2",
        ]
        .into_iter()
        .map(|arg| arg.into())
        .collect();
        assert_eq!(args, expected);
    }

    #[test]
    fn check_extract_parent_dir_and_src_file() {
        let src_path = "/path/to/file.txt";
        let src_path = Path::new(src_path);
        let (path, file_name) = extract_parent_dir_and_src_file(src_path).unwrap();
        assert_eq!(path, "/path/to");
        assert_eq!(file_name, "file.txt");
    }

    /// Test util functions which extract the counter example values from a property.
    #[test]
    fn check_concrete_vals_extractor_primitive() {
        let processed_items = [Property {
            description: "".to_string(),
            property_id: PropertyId {
                fn_name: Some("".to_string()),
                class: "assertion".to_string(),
                id: 1,
            },
            status: CheckStatus::Failure,
            reach: None,
            source_location: SourceLocation {
                column: None,
                file: None,
                function: None,
                line: None,
            },
            trace: Some(vec![TraceItem {
                step_type: "assignment".to_string(),
                lhs: Some("goto_symex$$return_value".to_string()),
                source_location: Some(SourceLocation {
                    column: None,
                    file: None,
                    function: Some("kani::any_raw_internal::<u8>".to_string()),
                    line: None,
                }),
                value: Some(TraceValue {
                    binary: Some("0000001100000001".to_string()),
                    data: Some(TraceData::NonBool("385".to_string())),
                    width: Some(16),
                    elements: None,
                }),
            }]),
        }];
        let (_, concrete_items) = extract_harness_values(&processed_items).pop().unwrap();
        let concrete_item = &concrete_items[0];

        assert!(matches!(concrete_item, ConcreteItem::Primitive(_)));
        if let ConcreteItem::Primitive(concrete_val) = concrete_item {
            assert_eq!(concrete_val.byte_arr, vec![1, 3]);
            assert_eq!(concrete_val.interp_val, "385");
        }
    }

    /// Test util functions which extract the counter example values from a property for arrays.
    #[test]
    fn check_concrete_vals_extractor_array() {
        let processed_items = [Property {
            description: "".to_string(),
            property_id: PropertyId {
                fn_name: Some("".to_string()),
                class: "assertion".to_string(),
                id: 1,
            },
            status: CheckStatus::Failure,
            reach: None,
            source_location: SourceLocation {
                column: None,
                file: None,
                function: None,
                line: None,
            },
            trace: Some(vec![
                TraceItem {
                    step_type: "assignment".to_string(),
                    lhs: Some("goto_symex$$return_value".to_string()),
                    source_location: Some(SourceLocation {
                        column: None,
                        file: None,
                        function: Some("kani::any_raw_array::<u16; 4>".to_string()),
                        line: None,
                    }),
                    value: Some(TraceValue {
                        binary: None,
                        data: None,
                        width: None,
                        elements: Some(vec![
                            TraceArrayValue {
                                value: TraceValue {
                                    binary: Some("11111111111111111111111111111111".to_string()),
                                    data: Some(TraceData::NonBool("4294967295".to_string())),
                                    width: Some(32),
                                    elements: None,
                                },
                            },
                            TraceArrayValue {
                                value: TraceValue {
                                    binary: Some("10000000000000000000000000000000".to_string()),
                                    data: Some(TraceData::NonBool("2147483648".to_string())),
                                    width: Some(32),
                                    elements: None,
                                },
                            },
                            TraceArrayValue {
                                value: TraceValue {
                                    binary: Some("11111111111111111111111111111111".to_string()),
                                    data: Some(TraceData::NonBool("4294967295".to_string())),
                                    width: Some(32),
                                    elements: None,
                                },
                            },
                            TraceArrayValue {
                                value: TraceValue {
                                    binary: Some("00000000000000000000000000000111".to_string()),
                                    data: Some(TraceData::NonBool("7".to_string())),
                                    width: Some(32),
                                    elements: None,
                                },
                            },
                        ]),
                    }),
                },
                // Since the array is of size 4, there are also TraceItems for each element of the array, which extract_harness_value should ignore.
                TraceItem {
                    step_type: "assignment".to_string(),
                    lhs: Some("goto_symex$$return_value".to_string()),
                    source_location: Some(SourceLocation {
                        column: None,
                        file: None,
                        function: Some("kani::any_raw_array::<u16; 4>".to_string()),
                        line: None,
                    }),
                    value: Some(TraceValue {
                        binary: Some("11111111111111111111111111111111".to_string()),
                        data: Some(TraceData::NonBool("4294967295".to_string())),
                        width: Some(32),
                        elements: None,
                    }),
                },
                TraceItem {
                    step_type: "assignment".to_string(),
                    lhs: Some("goto_symex$$return_value".to_string()),
                    source_location: Some(SourceLocation {
                        column: None,
                        file: None,
                        function: Some("kani::any_raw_array::<u16; 4>".to_string()),
                        line: None,
                    }),
                    value: Some(TraceValue {
                        binary: Some("10000000000000000000000000000000".to_string()),
                        data: Some(TraceData::NonBool("2147483648".to_string())),
                        width: Some(32),
                        elements: None,
                    }),
                },
                TraceItem {
                    step_type: "assignment".to_string(),
                    lhs: Some("goto_symex$$return_value".to_string()),
                    source_location: Some(SourceLocation {
                        column: None,
                        file: None,
                        function: Some("kani::any_raw_array::<u16; 4>".to_string()),
                        line: None,
                    }),
                    value: Some(TraceValue {
                        binary: Some("11111111111111111111111111111111".to_string()),
                        data: Some(TraceData::NonBool("4294967295".to_string())),
                        width: Some(32),
                        elements: None,
                    }),
                },
                TraceItem {
                    step_type: "assignment".to_string(),
                    lhs: Some("goto_symex$$return_value".to_string()),
                    source_location: Some(SourceLocation {
                        column: None,
                        file: None,
                        function: Some("kani::any_raw_array::<u16; 4>".to_string()),
                        line: None,
                    }),
                    value: Some(TraceValue {
                        binary: Some("00000000000000000000000000000111".to_string()),
                        data: Some(TraceData::NonBool("7".to_string())),
                        width: Some(32),
                        elements: None,
                    }),
                },
            ]),
        }];
        let (_, concrete_items) = extract_harness_values(&processed_items).pop().unwrap();
        let concrete_item = &concrete_items[0];

        assert!(matches!(concrete_item, ConcreteItem::Array(_)));
        if let ConcreteItem::Array(concrete_vals) = concrete_item {
            assert_eq!(concrete_vals.len(), 4);
            let first_val = &concrete_vals[0];
            assert_eq!(first_val.byte_arr, vec![255, 255, 255, 255]);
            assert_eq!(first_val.interp_val, "4294967295");
            let second_val = &concrete_vals[1];
            assert_eq!(second_val.byte_arr, vec![0, 0, 0, 128]);
            assert_eq!(second_val.interp_val, "2147483648");
            let third_val = &concrete_vals[2];
            assert_eq!(third_val.byte_arr, vec![255, 255, 255, 255]);
            assert_eq!(third_val.interp_val, "4294967295");
            let fourth_val = &concrete_vals[3];
            assert_eq!(fourth_val.byte_arr, vec![7, 0, 0, 0]);
            assert_eq!(fourth_val.interp_val, "7");
        }
    }
}
