// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use super::*;
use crate::call_cbmc::{ExitStatus, VerificationResult, VerificationStatus};
use serde_json::json;
use std::time::Instant;

/// Builds a fixture with CBMC 6.11 JSON-UI indentation.
/// `passing_checks` and `trace_steps` set the size of the result. Messages and results
/// appear in the same order for every fixture.
pub(crate) fn json_ui_fixture(passing_checks: u32, trace_steps: usize) -> String {
    let location = json!({"column": "3", "file": "fixture.rs", "function": "check", "line": "7"});
    let assignment = json!({
        "stepType": "assignment",
        "lhs": "goto_symex$$return_value$fixture",
        "sourceLocation": {
            "function": "kani::any_raw_internal::<u8, 1_usize>",
            "file": "fixture.rs",
            "line": "6"
        },
        "value": {"binary": "00101010", "data": "42", "width": 8}
    });
    let failure = json!({"stepType": "failure", "sourceLocation": location});
    let property = |id: String, description: &str, status: &str| {
        json!({
            "description": description, "property": id, "sourceLocation": location,
            "status": status
        })
    };
    let mut properties: Vec<_> = (1..=passing_checks)
        .map(|id| property(format!("check.assertion.{id}"), "passing {\n}\" \\ é", "SUCCESS"))
        .collect();
    let mut failed = property("check.assertion.999".into(), "failed check", "FAILURE");
    let mut steps = vec![assignment.clone(); trace_steps];
    steps.push(failure.clone());
    failed["trace"] = json!(steps);
    properties.push(failed);
    let mut reached = property("check.cover.1".into(), "reached", "FAILURE");
    let mut array_assignment = assignment;
    array_assignment["value"] =
        json!({"elements": [{"value": {"binary": "00000001", "data": true, "width": 8}}]});
    reached["trace"] = json!([array_assignment, failure]);
    properties.push(reached);
    properties.push(property("check.cover.2".into(), "unreached", "SUCCESS"));
    let mut output = serde_json::to_string_pretty(&json!([
        {"program": "CBMC fixture"},
        {"messageText": "warning before", "messageType": "WARNING"},
        {"result": properties},
        {"messageText": "warning after", "messageType": "WARNING"},
        {"cProverStatus": "failure"}
    ]))
    .unwrap();
    output.push('\n');
    output
}

fn pipe_fixture(bytes: &str, process_status: i32) -> Result<VerificationOutput> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async {
        let mut child = tokio::process::Command::new("sh")
            .args(["-c", "printf '%s' \"$1\"; exit \"$2\"", "cbmc-fixture", bytes])
            .arg(process_status.to_string())
            .kill_on_drop(true)
            .stdout(std::process::Stdio::piped())
            .spawn()?;
        process_cbmc_output(&mut child, Some).await
    })
}

pub(crate) fn compare_fixture(bytes: &str, status: i32) -> [VerificationOutput; 2] {
    let mut buffered = pipe_fixture("[\n]\n", status).unwrap();
    buffered.processed_items = serde_json::from_str(bytes).unwrap();
    [buffered, pipe_fixture(bytes, status).unwrap()]
}

#[test]
fn streamed_fixture_matches_buffered_untagged_items() {
    for (checks, steps) in [(64, 1), (1, 128)] {
        let bytes = json_ui_fixture(checks, steps);
        let buffered: Vec<ParserItem> = serde_json::from_str(&bytes).unwrap();
        let streamed = pipe_fixture(&bytes, 10).unwrap();
        assert_eq!(streamed.process_status, 10);
        assert_eq!(streamed.processed_items, buffered);
        let [
            ParserItem::Program { .. },
            ParserItem::Message { message_text: before, .. },
            ParserItem::Result { result },
            ParserItem::Message { message_text: after, .. },
            ParserItem::ProverStatus { _c_prover_status: status },
        ] = &streamed.processed_items[..]
        else {
            panic!("unexpected JSON-UI event order");
        };
        assert_eq!(
            (before.as_str(), after.as_str(), status.as_str()),
            ("warning before", "warning after", "failure")
        );
        assert_eq!(result.len(), checks as usize + 3);
        assert_eq!(result[0].property_id.to_cbmc_id(), "check.assertion.1");
        assert_eq!(result[0].source_location.column.as_deref(), Some("3"));
        assert_eq!(result[checks as usize].trace.as_ref().unwrap().len(), steps + 1);
        assert_eq!(result[checks as usize + 1].trace.as_ref().unwrap().len(), 2);
    }
}

#[test]
fn buffered_result_forms_and_listed_properties_pass_through_the_pipe() {
    let inline =
        "[\n  {\n    \"result\": []\n  },\n  {\n    \"cProverStatus\": \"success\"\n  }\n]\n";
    let reordered = r#"[
  {
    "extension": true,
    "result": [
      {
        "description": "check B",
        "property": "h.assertion.1",
        "sourceLocation": {"file": "h.rs", "line": "8"},
        "status": "SUCCESS"
      }
    ]
  },
  {
    "properties": [
      {"description": "check B", "name": "h.assertion.1", "sourceLocation": {}}
    ]
  }
]
"#;
    let output = pipe_fixture(inline, 0).unwrap();
    assert!(
        matches!(&output.processed_items[..], [ParserItem::Result { result }, ParserItem::ProverStatus { .. }] if result.is_empty())
    );
    let output = pipe_fixture(reordered, 0).unwrap();
    assert_eq!(output.processed_items, serde_json::from_str::<Vec<ParserItem>>(reordered).unwrap());
    assert!(matches!(
        &output.processed_items[..],
        [ParserItem::Result { result }, ParserItem::Properties { properties }]
            if result[0].property_id.to_cbmc_id() == "h.assertion.1"
                && properties[0].name == "h.assertion.1"
    ));
}

#[test]
fn incomplete_root_or_early_status_is_a_failed_verification() {
    let result = "  {\n    \"result\": [\n    ]\n  }";
    let terminal = "  {\n    \"cProverStatus\": \"success\"\n  }";
    let verify = |bytes: &str| {
        VerificationResult::from(pipe_fixture(bytes, 0).unwrap(), false, Instant::now())
    };
    assert_eq!(
        verify(&format!("[\n{result},\n{terminal}\n]\n")).status,
        VerificationStatus::Success
    );
    for bytes in [format!("[\n{result},\n{terminal}\n"), format!("[\n{terminal},\n{result}\n]\n")] {
        let output = verify(&bytes);
        assert_eq!(output.status, VerificationStatus::Failure, "{bytes}");
        assert!(matches!(output.results, Err(ExitStatus::IncompleteResults(0))));
    }
}

#[test]
fn text_outside_root_is_ignored() {
    let report = json_ui_fixture(1, 1);
    let bytes = format!("preamble\n{report}trailing text\n[\n]\n");
    let output = pipe_fixture(&bytes, 10).unwrap();
    assert!(output.complete);
    assert!(output.parse_error.is_none());
    assert_eq!(output.processed_items, serde_json::from_str::<Vec<ParserItem>>(&report).unwrap());
}

#[test]
fn malformed_result_is_a_failed_verification_even_with_exit_zero() {
    let bytes = json_ui_fixture(1, 1);
    for bad in [
        bytes.replacen("\n      },", "\n      }", 1),
        bytes.replacen("\n      }\n    ]", "\n      },\n    ]", 1),
        bytes.replacen("\"status\": \"SUCCESS\"", "\"status\": \"BAD\"", 1),
        bytes.replacen("    ]\n  },", "    ],\n  },", 1),
    ] {
        assert_ne!(bytes, bad);
        let output = pipe_fixture(&bad, 0).unwrap();
        assert!(output.parse_error.is_some());
        let result = VerificationResult::from(output, false, Instant::now());
        assert_eq!(result.status, VerificationStatus::Failure);
        assert!(matches!(result.results, Err(ExitStatus::Other(0))));
    }
}

#[test]
fn bad_framing_keeps_exit_status_and_truncates_the_offending_line() {
    let report = json_ui_fixture(1, 1);
    let before_close = report.strip_suffix("]\n").unwrap();
    // Put the error after the result and overall status, then write more than a pipe buffer.
    let unexpected = format!("bad framing {} end of offending line", "é".repeat(200));
    let bytes = format!("{before_close}{unexpected}\n]\n{}", "x".repeat(96 * 1024));
    let output = pipe_fixture(&bytes, 64).unwrap();
    assert_eq!(output.process_status, 64);
    assert!(!output.complete);
    let error = output.parse_error.as_ref().unwrap().to_string();
    let preview = format!("\"bad framing {}\"...", "é".repeat(148));
    assert_eq!(error, format!("Unexpected framing in CBMC JSON-UI array: {preview}"));
    let result = VerificationResult::from(output, false, Instant::now());
    assert_eq!(result.status, VerificationStatus::Failure);
    assert!(matches!(result.results, Err(ExitStatus::Other(64))));
}

#[test]
fn truncated_result_does_not_commit_properties() {
    let bytes = json_ui_fixture(1, 1);
    for delimiter in
        ["        \"trace\": [", "    ]\n  },", "  },\n  {\n    \"messageText\": \"warning after\""]
    {
        let (prefix, _) = bytes.split_once(delimiter).unwrap();
        let output = pipe_fixture(prefix, 0).unwrap();
        assert_eq!(output.processed_items.len(), 2);
        assert_eq!(
            VerificationResult::from(output, false, Instant::now()).status,
            VerificationStatus::Failure
        );
    }
}
