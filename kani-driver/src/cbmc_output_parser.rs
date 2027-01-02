// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Module for parsing CBMC's JSON output. In general, this output follows
//! the structure (corresponding to [`ParserItem`] below):
//!
//! ```text
//! [
//!     Program,
//!     Message,
//!     ...,
//!     Message,
//!     Result,
//!     Message,
//!     ProverStatus
//! ]
//! ```
//!
//! The parser included in this file reads from buffered input line by line, and
//! determines if an item can be processed after reading certain lines.
//!
//! The rest of code in this file is related to result postprocessing.

// NOTE: This module should be entirely "about" CBMC, so we should need to import
// anything from other modules of this crate, these should only be std + dependencies.
use anyhow::{Context, Result, bail, ensure};
use console::style;
use pathdiff::diff_paths;
use rustc_demangle::demangle;
use serde::{Deserialize, Deserializer, Serialize};

use std::env;
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, BufReader};
use tokio::process::Child;

// Delimiters emitted by CBMC's JSON-UI pretty-printer.
const ITEM_START: &str = "  {";
const ITEM_END: &str = "  }";
const ITEM_END_WITH_COMMA: &str = "  },";
const RESULT_FIELD_PREFIX: &str = "    \"result\":";
const RESULT_ARRAY_END: &str = "    ]";
const PROPERTY_START: &str = "      {";
const PROPERTY_END: &str = "      }";
const PROPERTY_END_WITH_COMMA: &str = "      },";
const PROPERTY_BODY_INDENT: &str = "        ";
const JSON_WHITESPACE: [char; 4] = [' ', '\t', '\n', '\r'];
const MAX_LINE_PREVIEW_CHARS: usize = 160;
const OBJECT_PREFIX: &str = "{\n";

/// A parser item is a top-level unit of output from the CBMC json format.
/// See the parser for more information on how they are processed.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
#[cfg_attr(test, derive(PartialEq, Eq))]
pub enum ParserItem {
    Program {
        program: String,
    },
    #[serde(rename_all = "camelCase")]
    Message {
        /// CBMC adds a message to its output before it sets the message's type and text. If it
        /// runs out of memory while it copies the text, it prints the message with its type
        /// only (and prints the text with the next message), so the text may be missing.
        #[serde(default)]
        message_text: String,
        message_type: String,
    },
    Result {
        result: Vec<Property>,
    },
    Properties {
        properties: Vec<ListedProperty>,
    },
    #[serde(rename_all = "camelCase")]
    ProverStatus {
        _c_prover_status: String,
    },
}

/// Struct that is equivalent to `ParserItem::Result`.
///
/// [`read_item`] uses this type to report a more specific error when a buffered
/// entry starts with `result` and fails to deserialize as a [`ParserItem`].
#[allow(unused)]
#[derive(Debug, Deserialize)]
struct ResultStruct {
    result: Vec<Property>,
}

/// Struct that represents a single property in the set of CBMC results.
///
/// Note: `reach` is not part of the parsed data, but it's useful to annotate
/// its reachability status.
#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(test, derive(PartialEq, Eq))]
pub struct Property {
    pub description: String,
    #[serde(rename = "property")]
    pub property_id: PropertyId,
    #[serde(rename = "sourceLocation")]
    pub source_location: SourceLocation,
    pub status: CheckStatus,
    pub reach: Option<CheckStatus>,
    pub trace: Option<Vec<TraceItem>>,
}

/// Struct that represents a single property listed by `--show-properties`.
#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(test, derive(PartialEq, Eq))]
pub struct ListedProperty {
    pub description: String,
    pub name: String,
    #[serde(rename = "sourceLocation")]
    pub source_location: SourceLocation,
}

/// CBMC's somewhat-ish consistent format for naming properties.
#[derive(Clone, Debug)]
#[cfg_attr(test, derive(PartialEq, Eq))]
pub struct PropertyId {
    pub fn_name: Option<String>,
    pub class: String,
    pub id: u32,
}

impl Property {
    const COVER_PROPERTY_CLASS: &'static str = "cover";
    const COVERAGE_PROPERTY_CLASS: &'static str = "code_coverage";
    const UNSUPPORTED_CONSTRUCT_PROPERTY_CLASS: &'static str = "unsupported_construct";

    pub fn property_class(&self) -> String {
        self.property_id.class.clone()
    }

    // Returns true if this is a code_coverage check
    pub fn is_code_coverage_property(&self) -> bool {
        self.property_id.class == Self::COVERAGE_PROPERTY_CLASS
    }

    /// Returns true if this is a cover property
    pub fn is_cover_property(&self) -> bool {
        self.property_id.class == Self::COVER_PROPERTY_CLASS
    }

    pub fn is_unsupported_construct_property(&self) -> bool {
        self.property_id.class == Self::UNSUPPORTED_CONSTRUCT_PROPERTY_CLASS
    }

    pub fn property_name(&self) -> String {
        let class = &self.property_id.class;
        let id = self.property_id.id;
        match &self.property_id.fn_name {
            Some(fn_name) => format!("{fn_name}.{class}.{id}"),
            None => format!("{class}.{id}"),
        }
    }

    pub fn has_property_class_format(string: &str) -> bool {
        string == "NaN" || string.chars().all(|c| c.is_ascii_lowercase() || c == '_' || c == '-')
    }
}

impl<'de> serde::Deserialize<'de> for PropertyId {
    /// Gets all property attributes from the property ID.
    ///
    /// In general, property IDs have the format `<function>.<class>.<counter>`.
    ///
    /// However, there are cases where we only get two attributes:
    ///  * `<class>.<counter>` (the function is a CBMC builtin)
    ///  * `<function>.<counter>` (missing function definition)
    ///
    /// In these cases, we try to determine if the attribute is a function or not
    /// based on its characters (we assume property classes are a combination
    /// of lowercase letters and the characters `_` and `-`). But this is not completely
    /// reliable. CBMC should be able to provide these attributes as separate fields
    /// in the JSON output: <https://github.com/diffblue/cbmc/issues/7069>
    fn deserialize<D>(d: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let id_str = String::deserialize(d)?;

        // Handle a special case that doesn't respect the format, and appears at
        // least in the test `tests/expected/dynamic-error-trait/main.rs` with
        // the description "recursion unwinding assertion".
        //
        // As of CBMC 5.74.0, the property ID is `<function>.recursion`.
        // In earlier versions, it would just be `.recursion`.
        if id_str.ends_with(".recursion") {
            let attributes: Vec<&str> = id_str.splitn(2, '.').collect();
            let fn_name = if attributes[0].is_empty() {
                None
            } else {
                Some(format!("{:#}", demangle(attributes[0])))
            };
            return Ok(PropertyId { fn_name, class: "recursion".to_owned(), id: 1 });
        };

        // Split the property name into three from the end, using `.` as the separator
        let property_attributes: Vec<&str> = id_str.rsplitn(3, '.').collect();
        let attributes_tuple = match property_attributes.len() {
            // The general case, where we get all the attributes
            3 => {
                // Since mangled function names may contain `.`, we check if
                // `property_attributes[1]` has the class format. If it doesn't,
                // it means we've split a function name, so we rebuild it and
                // demangle it.
                if Property::has_property_class_format(property_attributes[1]) {
                    let name = format!("{:#}", demangle(property_attributes[2]));
                    (Some(name), property_attributes[1], property_attributes[0])
                } else {
                    let full_name =
                        format!("{}.{}", property_attributes[2], property_attributes[1]);
                    let name = format!("{:#}", demangle(&full_name));
                    (Some(name), "missing_definition", property_attributes[0])
                }
            }
            2 => {
                // The case where `property_attributes[1]` could be a function
                // or a class. If it has the class format, then it's likely a
                // class (functions are usually mangled names which contain many
                // other symbols).
                if Property::has_property_class_format(property_attributes[1]) {
                    (None, property_attributes[1], property_attributes[0])
                } else {
                    let name = format!("{:#}", demangle(property_attributes[1]));
                    (Some(name), "missing_definition", property_attributes[0])
                }
            }
            // The case we don't expect. It's best to fail with an informative message.
            _ => unreachable!("Found property which doesn't have 2 or 3 attributes"),
        };
        // Do more sanity checks, just in case.
        assert!(
            attributes_tuple.2.chars().all(|c| c.is_ascii_digit()),
            "Found property counter that doesn't match number format"
        );
        // Return tuple after converting counter from string into number.
        // Safe to do because we've checked the format earlier.
        let class = String::from(attributes_tuple.1);
        Ok(PropertyId {
            fn_name: attributes_tuple.0,
            class,
            id: attributes_tuple.2.parse().unwrap(),
        })
    }
}

impl PropertyId {
    /// CBMC's property id format, with the demangled function name (as `Deserialize` above
    /// produces it). Unlike [`Property::property_name`], a display rendering that always uses the
    /// three-part shape, this keeps the shorter `missing_definition` and `recursion` forms.
    pub fn to_cbmc_id(&self) -> String {
        if self.class == "recursion" && self.id == 1 {
            return match &self.fn_name {
                Some(name) => format!("{name}.recursion"),
                None => ".recursion".to_string(),
            };
        }
        if self.class == "missing_definition" {
            return match &self.fn_name {
                Some(name) => format!("{name}.{}", self.id),
                None => format!("{}.{}", self.class, self.id),
            };
        }
        match &self.fn_name {
            Some(name) => format!("{name}.{}.{}", self.class, self.id),
            None => format!("{}.{}", self.class, self.id),
        }
    }
}

/// Struct that represents a CBMC source location.
///
/// Source locations may be completely empty, which is why
/// all members are optional.
#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(test, derive(PartialEq, Eq))]
pub struct SourceLocation {
    pub column: Option<String>,
    pub file: Option<String>,
    pub function: Option<String>,
    pub line: Option<String>,
}

impl SourceLocation {
    /// Determines if fundamental parts of a source location are missing.
    pub fn is_missing(&self) -> bool {
        self.file.is_none() && self.function.is_none()
    }
}

/// `Display` implement for `SourceLocation`.
///
/// This is used to format source locations for individual checks. But source
/// locations may be printed in a different way in other places (e.g., in the
/// "Failed Checks" summary at the end).
///
/// Source locations formatted this way will look like:
/// `<file>:<line>:<column> in function <function>`
/// if all attributes were specified. Otherwise, we:
///  * Omit `in function <function>` if the function isn't specified.
///  * Use `Unknown file` instead of `<file>:<line>:<column>` if the file isn't
///    specified.
///  * Lines and columns are only formatted if they were specified and preceding
///    attribute was formatted.
impl std::fmt::Display for SourceLocation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(file) = self.file.clone() {
            let file_path = filepath(file);
            write!(f, "{file_path}")?;
            if let Some(line) = self.line.clone() {
                write!(f, ":{line}")?;
                if let Some(column) = self.column.clone() {
                    write!(f, ":{column}")?;
                }
            }
        } else {
            write!(f, "Unknown file")?;
        }
        if let Some(function) = self.function.clone() {
            let demangled_function = demangle(&function);
            write!(f, " in function {demangled_function:#}")?;
        }
        Ok(())
    }
}

/// Returns a path relative to the current working directory.
fn filepath(file: String) -> String {
    let file_path = PathBuf::from(file.clone());
    let cur_dir = env::current_dir().unwrap();

    let diff_path_opt = diff_paths(file_path, cur_dir);
    if let Some(diff_path) = diff_path_opt {
        diff_path.into_os_string().into_string().unwrap()
    } else {
        file
    }
}

/// Struct that represents traces.
///
/// In general, traces may include more information than this, but this is not
/// documented anywhere. So we ignore the rest for now.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(PartialEq, Eq))]
pub struct TraceItem {
    pub step_type: String,
    pub lhs: Option<String>,
    pub source_location: Option<SourceLocation>,
    pub value: Option<TraceValue>,
}

/// Struct that represents a trace value.
///
/// Note: this struct can have a lot of different fields depending on the value type.
/// The fields included right now are relevant to primitive types and arrays.
#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(test, derive(PartialEq, Eq))]
pub struct TraceValue {
    pub binary: Option<String>,
    pub data: Option<TraceData>,
    pub width: Option<u32>,
    // Invariant: elements is Some iff binary, data, and width are None.
    pub elements: Option<Vec<TraceArrayValue>>,
}

/// Struct that represents an element of an array in a trace.
#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(test, derive(PartialEq, Eq))]
pub struct TraceArrayValue {
    pub value: TraceValue,
}

/// Enum that represents a trace data item.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
#[cfg_attr(test, derive(PartialEq, Eq))]
pub enum TraceData {
    NonBool(String),
    Bool(bool),
}

impl std::fmt::Display for TraceData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NonBool(trace_data) => write!(f, "{trace_data}"),
            Self::Bool(trace_data) => write!(f, "{trace_data}"),
        }
    }
}

#[derive(Copy, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
pub enum CheckStatus {
    Failure,
    Covered,   // for `code_coverage` properties only
    Satisfied, // for `cover` properties only
    Success,
    Undetermined,
    Unknown,
    Unreachable,
    Uncovered,     // for `code_coverage` properties only
    Unsatisfiable, // for `cover` properties only
    Error,         // returned by CBMC when using SMT solvers
}

impl std::fmt::Display for CheckStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let check_str = match self {
            CheckStatus::Satisfied => style("SATISFIED").green(),
            CheckStatus::Success => style("SUCCESS").green(),
            CheckStatus::Covered => style("COVERED").green(),
            CheckStatus::Uncovered => style("UNCOVERED").red(),
            CheckStatus::Failure => style("FAILURE").red(),
            CheckStatus::Unreachable => style("UNREACHABLE").yellow(),
            CheckStatus::Undetermined => style("UNDETERMINED").yellow(),
            // CBMC 6+ uses UNKNOWN when another property of undefined behavior failed, making it
            // impossible to definitively conclude whether other properties hold or not.
            CheckStatus::Unknown => style("UNDETERMINED").yellow(),
            CheckStatus::Unsatisfiable => style("UNSATISFIABLE").yellow(),
            // CBMC returns ERROR when using SMT solvers and the solver encounters an error.
            CheckStatus::Error => style("ERROR").red(),
        };
        write!(f, "{check_str}")
    }
}

#[derive(Default, PartialEq)]
enum ArrayPosition {
    #[default]
    Start,
    FirstItem,
    NextItem,
    LastItem,
    Closed,
}

/// Reads the CBMC JSON-UI root array. A verification report contains these entries.
///
/// - `program` reports the CBMC version.
/// - `messageText` carries messages that can appear between other entries.
/// - `result` contains an array of verification properties.
/// - `cProverStatus` follows the result when CBMC finishes the report.
///
/// The parser uses CBMC's two-space indentation to read one property at a time.
/// [Streaming array support](https://github.com/serde-rs/json/issues/404) would let
/// `serde_json` read the array one element at a time.
#[derive(Default)]
struct Parser {
    position: ArrayPosition,
}

impl Parser {
    async fn read_output(
        &mut self,
        reader: &mut (impl AsyncBufRead + Unpin),
    ) -> Result<Option<ParserItem>> {
        let mut line = String::new();
        while read_line(reader, &mut line).await? {
            match (line.trim_end_matches(JSON_WHITESPACE), &self.position) {
                ("", _) => {}
                ("[", ArrayPosition::Start) => self.position = ArrayPosition::FirstItem,
                (_, ArrayPosition::Start) => {}
                ("]", ArrayPosition::FirstItem | ArrayPosition::LastItem) => {
                    self.position = ArrayPosition::Closed;
                    return Ok(None);
                }
                (ITEM_START, ArrayPosition::FirstItem | ArrayPosition::NextItem) => {
                    if let Some((item, comma)) = read_item(reader, &mut line).await? {
                        self.position =
                            if comma { ArrayPosition::NextItem } else { ArrayPosition::LastItem };
                        return Ok(Some(item));
                    }
                    return Ok(None);
                }
                _ => bail!("Unexpected framing in CBMC JSON-UI array: {}", line_preview(&line)),
            }
        }
        Ok(None)
    }
}

fn line_preview(line: &str) -> String {
    let mut chars = line.trim_end_matches(['\r', '\n']).chars();
    let prefix: String = chars.by_ref().take(MAX_LINE_PREVIEW_CHARS).collect();
    let ellipsis = if chars.next().is_some() { "..." } else { "" };
    format!("{prefix:?}{ellipsis}")
}

fn decode_error_line(input: &str, line: &str, error: &serde_json::Error) -> String {
    // CBMC's closing delimiter is replaced with `}` in the input passed to serde.
    let error_line = error.line().checked_sub(1).and_then(|index| input.lines().nth(index));
    line_preview(match error_line {
        Some(text) if text != "}" => text,
        _ => line,
    })
}

async fn read_line(reader: &mut (impl AsyncBufRead + Unpin), line: &mut String) -> Result<bool> {
    line.clear();
    Ok(reader.read_line(line).await.context("Failed to read CBMC JSON-UI output")? != 0)
}

async fn read_item(
    reader: &mut (impl AsyncBufRead + Unpin),
    line: &mut String,
) -> Result<Option<(ParserItem, bool)>> {
    if !read_line(reader, line).await? {
        return Ok(None);
    }
    if line.trim_end_matches(JSON_WHITESPACE).strip_prefix(RESULT_FIELD_PREFIX) == Some(" [") {
        let Some(result) = read_result(reader, line).await? else { return Ok(None) };
        if !read_line(reader, line).await? {
            return Ok(None);
        }
        let comma = match line.trim_end_matches(JSON_WHITESPACE) {
            ITEM_END => false,
            ITEM_END_WITH_COMMA => true,
            _ => bail!("Expected end of CBMC result object: {}", line_preview(line)),
        };
        return Ok(Some((ParserItem::Result { result }, comma)));
    }

    let mut input = String::from(OBJECT_PREFIX);
    loop {
        match line.trim_end_matches(JSON_WHITESPACE) {
            end @ (ITEM_END | ITEM_END_WITH_COMMA) => {
                input.push('}');
                let item = serde_json::from_str(&input)
                    .or_else(|error| {
                        // Report why a `result` entry in an unexpected layout failed to decode.
                        if input[OBJECT_PREFIX.len()..].starts_with(RESULT_FIELD_PREFIX) {
                            serde_json::from_str::<ResultStruct>(&input)?;
                        }
                        Err(error)
                    })
                    .map_err(|error| {
                        let preview = decode_error_line(&input, line, &error);
                        anyhow::Error::new(error)
                            .context(format!("Failed to decode CBMC JSON-UI object near {preview}"))
                    })?;
                return Ok(Some((item, end.ends_with(','))));
            }
            _ => input.push_str(line),
        }
        if !read_line(reader, line).await? {
            return Ok(None);
        }
    }
}

async fn read_result(
    reader: &mut (impl AsyncBufRead + Unpin),
    line: &mut String,
) -> Result<Option<Vec<Property>>> {
    let mut result = Vec::new();
    let mut position = ArrayPosition::FirstItem;
    while read_line(reader, line).await? {
        let text = line.trim_end_matches(JSON_WHITESPACE);
        if text == RESULT_ARRAY_END
            && matches!(position, ArrayPosition::FirstItem | ArrayPosition::LastItem)
        {
            return Ok(Some(result));
        }
        ensure!(
            text == PROPERTY_START && position != ArrayPosition::LastItem,
            "Expected a CBMC result property or end of the result array: {}",
            line_preview(line)
        );

        let mut input = String::from(OBJECT_PREFIX);
        loop {
            if !read_line(reader, line).await? {
                return Ok(None);
            }
            match line.trim_end_matches(JSON_WHITESPACE) {
                end @ (PROPERTY_END | PROPERTY_END_WITH_COMMA) => {
                    input.push('}');
                    let property = serde_json::from_str::<Property>(&input).map_err(|error| {
                        let preview = decode_error_line(&input, line, &error);
                        anyhow::Error::new(error).context(format!(
                            "Failed to decode CBMC result property {} near {preview}",
                            result.len() + 1
                        ))
                    })?;
                    result.push(property);
                    position = if end.ends_with(',') {
                        ArrayPosition::NextItem
                    } else {
                        ArrayPosition::LastItem
                    };
                    break;
                }
                _ => {
                    ensure!(
                        line.starts_with(PROPERTY_BODY_INDENT),
                        "Unexpected framing in CBMC result property: {}",
                        line_preview(line)
                    );
                    input.push_str(line);
                }
            }
        }
    }
    Ok(None)
}

/// The verification output, as extracted by the CBMC output parser.
pub struct VerificationOutput {
    pub process_status: i32,
    pub processed_items: Vec<ParserItem>,
    /// True if the root array was closed.
    pub complete: bool,
    /// A malformed JSON-UI report, independent of CBMC's exit status.
    pub parse_error: Option<anyhow::Error>,
}

/// The main function to process CBMC's output.
///
/// This streams CBMC's output to be processed item-by-item with `eager_filter`.
///
/// In general, a filter will pre-process an item (this may or may not transform the item),
/// then formatted (according to the output format) and print.
///
/// The cbmc process status is returned, along with the (post-filter) items.
pub async fn process_cbmc_output(
    process: &mut Child,
    mut eager_filter: impl FnMut(ParserItem) -> Option<ParserItem>,
) -> Result<VerificationOutput> {
    let stdout = process.stdout.as_mut().unwrap();
    let mut stdout_reader = BufReader::new(stdout);
    let mut parser = Parser::default();
    // This should run until stdout is closed (which should mean the process
    // exited) or the specified timeout is reached
    let mut processed_items = Vec::new();
    let parse_error = loop {
        match parser.read_output(&mut stdout_reader).await {
            Ok(Some(item)) => {
                if let Some(item) = eager_filter(item) {
                    processed_items.push(item);
                }
            }
            Ok(None) => break None,
            Err(error) if error.is::<std::io::Error>() => return Err(error),
            Err(error) => break Some(error),
        }
    };

    // Discard any text after the root array or a parse error, without closing CBMC's pipe early.
    tokio::io::copy(&mut stdout_reader, &mut tokio::io::sink())
        .await
        .context("Failed to drain CBMC JSON-UI output")?;

    // This will get us the process's exit code
    let status = process.wait().await?;

    let process_status = match (status.code(), status.signal()) {
        // normal unix exit codes (cbmc uses currently 0-10)
        // https://github.com/diffblue/cbmc/blob/develop/src/util/exit_codes.h
        (Some(x), _) => x,
        // process exited with signal (e.g. OOM-killed)
        // bash/zsh have a convention for translating signal number to exit code:
        // https://tldp.org/LDP/abs/html/exitcodes.html
        (_, Some(x)) => 128 + x,
        // I think this shouldn't happen? either exit or signal, right?
        (None, None) => unreachable!("Process exited with neither status code nor signal?"),
    };

    Ok(VerificationOutput {
        process_status,
        processed_items,
        complete: parser.position == ArrayPosition::Closed,
        parse_error,
    })
}

/// Takes (by ownership) a vector of messages, and returns that vector with the `Result`
/// (if any) removed from it and returned separately.
pub fn extract_results(mut items: Vec<ParserItem>) -> (Vec<ParserItem>, Option<Vec<Property>>) {
    let result_idx = items.iter().position(|x| matches!(x, ParserItem::Result { .. }));
    if let Some(result_idx) = result_idx {
        let result = items.remove(result_idx);
        if let ParserItem::Result { result } = result {
            (items, Some(result))
        } else {
            unreachable!() // We filtered for this to be true
        }
    } else {
        // No results
        (items, None)
    }
}

#[cfg(test)]
pub(crate) mod json_ui_fixtures;

#[cfg(test)]
mod tests {
    use super::json_ui_fixtures::json_ui_fixture;
    use super::*;

    #[test]
    fn pipe_read_error_does_not_commit_a_partial_result() {
        use std::io;
        use std::pin::Pin;
        use std::task::{Context, Poll};
        use tokio::io::{AsyncRead, AsyncReadExt, ReadBuf};

        struct BrokenPipe;
        impl AsyncRead for BrokenPipe {
            fn poll_read(
                self: Pin<&mut Self>,
                _: &mut Context<'_>,
                _: &mut ReadBuf<'_>,
            ) -> Poll<io::Result<()>> {
                Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()))
            }
        }

        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        rt.block_on(async {
            let bytes = json_ui_fixture(1, 1);
            let (prefix, _) = bytes.split_once("    ]\n  },").unwrap();
            let mut reader = BufReader::new(prefix.as_bytes().chain(BrokenPipe));
            let mut parser = Parser::default();
            assert!(matches!(
                parser.read_output(&mut reader).await.unwrap(),
                Some(ParserItem::Program { .. })
            ));
            assert!(matches!(
                parser.read_output(&mut reader).await.unwrap(),
                Some(ParserItem::Message { .. })
            ));
            let error = parser.read_output(&mut reader).await.unwrap_err();
            assert_eq!(
                error.downcast_ref::<io::Error>().unwrap().kind(),
                io::ErrorKind::BrokenPipe
            );
        });
    }

    #[test]
    fn cancelling_a_pending_pipe_read_does_not_commit_a_partial_result() {
        use std::future::{Future, poll_fn};
        use std::task::Poll;
        use tokio::io::AsyncReadExt;

        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        rt.block_on(async {
            let bytes = json_ui_fixture(1, 1);
            let (prefix, _) = bytes.split_once("    ]\n  },").unwrap();
            let (tail, writer) = tokio::io::duplex(64);
            let mut reader = BufReader::new(prefix.as_bytes().chain(tail));
            let mut parser = Parser::default();
            assert!(matches!(
                parser.read_output(&mut reader).await.unwrap(),
                Some(ParserItem::Program { .. })
            ));
            assert!(matches!(
                parser.read_output(&mut reader).await.unwrap(),
                Some(ParserItem::Message { .. })
            ));
            assert!(matches!(parser.position, ArrayPosition::NextItem));
            let mut read = Box::pin(parser.read_output(&mut reader));
            poll_fn(|cx| {
                assert!(read.as_mut().poll(cx).is_pending());
                Poll::Ready(())
            })
            .await;
            drop(read);
            assert!(matches!(parser.position, ArrayPosition::NextItem));
            // The caller discards the reader and parser on cancellation. Keep the writer
            // alive until the pending read is dropped, so EOF cannot finish the result.
            drop(writer);
        });
    }

    #[test]
    fn check_property_id_deserialization_general() {
        let prop_id_string = "\"alloc::raw_vec::RawVec::<u8>::allocate_in.sanity_check.1\"";
        let prop_id_result: Result<PropertyId, serde_json::Error> =
            serde_json::from_str(prop_id_string);
        let prop_id = prop_id_result.unwrap();
        assert_eq!(
            prop_id.fn_name,
            Some(String::from("alloc::raw_vec::RawVec::<u8>::allocate_in"))
        );
        assert_eq!(prop_id.class, String::from("sanity_check"));
        assert_eq!(prop_id.id, 1);

        let dummy_prop = Property {
            description: "".to_string(),
            property_id: prop_id,
            source_location: SourceLocation {
                function: None,
                file: None,
                column: None,
                line: None,
            },
            status: CheckStatus::Success,
            reach: None,
            trace: None,
        };
        assert_eq!(dummy_prop.property_name(), prop_id_string[1..prop_id_string.len() - 1]);
    }

    #[test]
    fn check_property_id_deserialization_only_name() {
        let prop_id_string = "\"alloc::raw_vec::RawVec::<u8>::allocate_in.1\"";
        let prop_id_result: Result<PropertyId, serde_json::Error> =
            serde_json::from_str(prop_id_string);
        dbg!(&prop_id_result);
        let prop_id = prop_id_result.unwrap();
        assert_eq!(
            prop_id.fn_name,
            Some(String::from("alloc::raw_vec::RawVec::<u8>::allocate_in"))
        );
        assert_eq!(prop_id.class, "missing_definition");
        assert_eq!(prop_id.id, 1);

        let dummy_prop = Property {
            description: "".to_string(),
            property_id: prop_id,
            source_location: SourceLocation {
                function: None,
                file: None,
                column: None,
                line: None,
            },
            status: CheckStatus::Success,
            reach: None,
            trace: None,
        };
        assert_eq!(
            dummy_prop.property_name(),
            "alloc::raw_vec::RawVec::<u8>::allocate_in.missing_definition.1"
        );
    }

    #[test]
    fn check_property_id_deserialization_only_class() {
        let prop_id_string = "\"assertion.1\"";
        let prop_id_result: Result<PropertyId, serde_json::Error> =
            serde_json::from_str(prop_id_string);
        let prop_id = prop_id_result.unwrap();
        assert_eq!(prop_id.fn_name, None);
        assert_eq!(prop_id.class, String::from("assertion"));
        assert_eq!(prop_id.id, 1);

        let dummy_prop = Property {
            description: "".to_string(),
            property_id: prop_id,
            source_location: SourceLocation {
                function: None,
                file: None,
                column: None,
                line: None,
            },
            status: CheckStatus::Success,
            reach: None,
            trace: None,
        };
        assert_eq!(dummy_prop.property_name(), prop_id_string[1..prop_id_string.len() - 1]);
    }

    #[test]
    fn check_property_id_deserialization_special() {
        let prop_id_string = "\".recursion\"";
        let prop_id_result: Result<PropertyId, serde_json::Error> =
            serde_json::from_str(prop_id_string);
        let prop_id = prop_id_result.unwrap();
        assert_eq!(prop_id.fn_name, None);
        assert_eq!(prop_id.class, String::from("recursion"));
        assert_eq!(prop_id.id, 1);

        let dummy_prop = Property {
            description: "".to_string(),
            property_id: prop_id,
            source_location: SourceLocation {
                function: None,
                file: None,
                column: None,
                line: None,
            },
            status: CheckStatus::Success,
            reach: None,
            trace: None,
        };
        assert_eq!(dummy_prop.property_name(), "recursion.1");
    }

    #[test]
    fn check_property_id_deserialization_special_name() {
        let prop_id_string = "\"alloc::raw_vec::RawVec::<u8>::allocate_in.recursion\"";
        let prop_id_result: Result<PropertyId, serde_json::Error> =
            serde_json::from_str(prop_id_string);
        let prop_id = prop_id_result.unwrap();
        assert_eq!(
            prop_id.fn_name,
            Some(String::from("alloc::raw_vec::RawVec::<u8>::allocate_in"))
        );
        assert_eq!(prop_id.class, String::from("recursion"));
        assert_eq!(prop_id.id, 1);

        let dummy_prop = Property {
            description: "".to_string(),
            property_id: prop_id,
            source_location: SourceLocation {
                function: None,
                file: None,
                column: None,
                line: None,
            },
            status: CheckStatus::Success,
            reach: None,
            trace: None,
        };
        assert_eq!(
            dummy_prop.property_name(),
            "alloc::raw_vec::RawVec::<u8>::allocate_in.recursion.1"
        );
    }

    #[test]
    #[should_panic]
    fn check_property_id_deserialization_panics() {
        let prop_id_string = "\"not_a_property_ID\"";
        let prop_id_result: Result<PropertyId, serde_json::Error> =
            serde_json::from_str(prop_id_string);
        let _prop_id = prop_id_result.unwrap();
    }

    #[test]
    fn to_cbmc_id_general_form() {
        let with_fn = PropertyId {
            fn_name: Some("alloc::raw_vec::RawVec::<u8>::allocate_in".to_string()),
            class: "sanity_check".to_string(),
            id: 1,
        };
        assert_eq!(
            with_fn.to_cbmc_id(),
            "alloc::raw_vec::RawVec::<u8>::allocate_in.sanity_check.1"
        );

        let without_fn = PropertyId { fn_name: None, class: "assertion".to_string(), id: 7 };
        assert_eq!(without_fn.to_cbmc_id(), "assertion.7");
    }

    #[test]
    fn to_cbmc_id_missing_definition_shorter_forms() {
        let with_fn = PropertyId {
            fn_name: Some("alloc::raw_vec::RawVec::<u8>::allocate_in".to_string()),
            class: "missing_definition".to_string(),
            id: 1,
        };
        assert_eq!(with_fn.to_cbmc_id(), "alloc::raw_vec::RawVec::<u8>::allocate_in.1");

        let without_fn =
            PropertyId { fn_name: None, class: "missing_definition".to_string(), id: 3 };
        assert_eq!(without_fn.to_cbmc_id(), "missing_definition.3");
    }

    #[test]
    fn to_cbmc_id_recursion_form() {
        let with_fn = PropertyId {
            fn_name: Some("alloc::raw_vec::RawVec::<u8>::allocate_in".to_string()),
            class: "recursion".to_string(),
            id: 1,
        };
        assert_eq!(with_fn.to_cbmc_id(), "alloc::raw_vec::RawVec::<u8>::allocate_in.recursion");

        let without_fn = PropertyId { fn_name: None, class: "recursion".to_string(), id: 1 };
        assert_eq!(without_fn.to_cbmc_id(), ".recursion");
    }

    #[test]
    fn check_trace_value_deserialization_works() {
        let data = format!(
            r#"{{
            "binary": "{:0>1000}",
            "data": "0",
            "name": "integer",
            "type": "unsigned __CPROVER_bitvector[960]",
            "width": 960
        }}"#,
            0
        );
        let trace_value: Result<TraceValue, _> = serde_json::from_str(&data);
        assert!(trace_value.is_ok());
    }

    /// Checks that a valid CBMC "result" item can be deserialized into a
    /// `ParserItem` or `ResultStruct`.
    #[test]
    fn check_result_deserialization_works() {
        let data = r#"{
            "result": [
                {
                    "description": "assertion failed: 1 > 2",
                    "property": "long_function_name.assertion.1",
                    "sourceLocation": {
                        "column": "16",
                        "file": "/home/ubuntu/file.rs",
                        "function": "long_function_name",
                        "line": "815"
                    },
                    "status": "SUCCESS"
                }
            ]
        }"#;
        let parser_item: Result<ParserItem, _> = serde_json::from_str(data);
        let result_struct: Result<ResultStruct, _> = serde_json::from_str(data);
        assert!(parser_item.is_ok());
        assert!(result_struct.is_ok());
    }

    /// Checks that a CBMC "properties" item, as printed by `--show-properties`,
    /// can be deserialized into a `ParserItem`.
    #[test]
    fn check_properties_deserialization_works() {
        let data = r#"{
            "properties": [
                {
                    "class": "assertion",
                    "description": "assertion failed: x.wrapping_add(0) == x",
                    "expression": "x == x",
                    "name": "main.assertion.1",
                    "sourceLocation": {
                        "column": "5",
                        "comment": "assertion failed: x.wrapping_add(0) == x",
                        "file": "/home/ubuntu/main.rs",
                        "function": "main",
                        "line": "9",
                        "propertyClass": "assertion",
                        "propertyId": "main.assertion.1"
                    }
                }
            ]
        }"#;
        let parser_item: ParserItem = serde_json::from_str(data).unwrap();
        assert!(
            matches!(parser_item, ParserItem::Properties { properties } if properties[0].name == "main.assertion.1")
        );
    }

    /// A message that CBMC printed without its text, because it ran out of memory while it
    /// copied the text, is still a message, not an item the parser fails on.
    #[test]
    fn check_message_without_text_is_parsed() {
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        rt.block_on(async {
            let bytes = "[\n  {\n    \"messageType\": \"STATUS-MESSAGE\"\n  },\n";
            let mut reader = BufReader::new(bytes.as_bytes());
            let mut parser = Parser::default();
            assert!(matches!(
                parser.read_output(&mut reader).await.unwrap(),
                Some(ParserItem::Message { message_text, message_type })
                    if message_text.is_empty() && message_type == "STATUS-MESSAGE"
            ));
        });
        // The text is the only field that may be missing: an object without a type is not a
        // message, so a `result` item is never mistaken for one.
        assert!(serde_json::from_str::<ParserItem>(r#"{"messageText": "text"}"#).is_err());
    }

    #[test]
    fn check_property_id_round_trips() {
        let cases = [
            "alloc::raw_vec::RawVec::<u8>::allocate_in.sanity_check.1",
            "alloc::raw_vec::RawVec::<u8>::allocate_in.1",
            "assertion.1",
            "alloc::raw_vec::RawVec::<u8>::allocate_in.recursion",
        ];
        for prop_id_string in cases {
            let prop_id: PropertyId = serde_json::from_str(&format!("{prop_id_string:?}")).unwrap();
            assert_eq!(prop_id.to_cbmc_id(), prop_id_string, "round trip for {prop_id_string:?}");
        }
    }
}
