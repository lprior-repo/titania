use titania_core::{LaneFailure, LaneOutcome};

use super::deny_normalization_outcome;
use crate::{command::mock_output, deny_normalizer::normalize_deny_json};

const VULN: &str = r#"{"type":"diagnostic","fields":{"code":"vulnerability","graphs":[{"Krate":{"name":"serde_json","version":"1.0.150"}}],"labels":[{"column":1,"line":75,"message":"security vulnerability detected","span":"serde_json 1.0.150 registry+https://github.com/rust-lang/crates.io-index"}],"message":"advisory","severity":"error"}}"#;
const DUP_WARNING: &str = r#"{"type":"diagnostic","fields":{"code":"duplicate","graphs":[{"Krate":{"name":"serde","version":"1.0.193"}}],"labels":[{"column":1,"line":1,"message":"dup","span":"serde 1.0.193"}],"message":"found 2 duplicate entries for crate 'serde'","severity":"warning"}}"#;
const UNKNOWN_WARNING: &str = r#"{"type":"diagnostic","fields":{"code":"advisory-not-detected","graphs":[],"labels":[{"column":12,"line":7,"message":"no crate matched advisory criteria","span":"RUSTSEC-2024-0436"}],"message":"advisory was not encountered","severity":"warning"}}"#;

fn outcome(exit: i32, input: &str) -> LaneOutcome {
    let output = mock_output(exit, b"", input.as_bytes()).unwrap();
    deny_normalization_outcome(&output, &normalize_deny_json(input))
}

fn rules(outcome: &LaneOutcome) -> Vec<&str> {
    match outcome {
        LaneOutcome::Findings { findings } => {
            findings.iter().map(|finding| finding.rule_id().as_str()).collect()
        }
        other => panic!("expected findings, got {other:?}"),
    }
}

#[test]
fn stray_non_json_line_does_not_discard_vulnerability_findings() {
    let outcome = outcome(1, &format!("Fetching advisory database\n{VULN}\nadvisories FAILED\n"));
    assert_eq!(rules(&outcome), vec!["DENY_ADVISORY"]);
    assert!(!outcome.is_pass());
}

#[test]
fn malformed_json_line_with_findings_adds_malformed_reject_finding() {
    let outcome = outcome(1, &format!("{VULN}\n{{\"broken\n"));
    assert_eq!(rules(&outcome), vec!["DENY_ADVISORY", "DENY_MALFORMED_OUTPUT"]);
    let LaneOutcome::Findings { findings } = &outcome else {
        panic!("expected findings");
    };
    assert_eq!(findings[1].message(), "malformed cargo-deny JSON lines: 1");
    assert!(findings[1].is_reject());
}

#[test]
fn malformed_json_line_without_findings_is_failed_suspicious() {
    let outcome = outcome(0, "{\"broken\n");
    assert_eq!(
        outcome,
        LaneOutcome::Failed {
            failure: LaneFailure::Suspicious {
                tool: String::from("cargo-deny"),
                evidence: String::from("malformed cargo-deny JSON lines: 1"),
            }
        }
    );
}

#[test]
fn plain_text_progress_lines_alone_are_clean_on_exit_zero() {
    let outcome = outcome(0, "Fetching advisory database\nadvisories ok\n");
    assert!(matches!(outcome, LaneOutcome::Clean { .. }), "got {outcome:?}");
}

#[test]
fn warning_only_duplicates_with_exit_zero_pass() {
    let outcome = outcome(0, DUP_WARNING);
    assert_eq!(rules(&outcome), vec!["DENY_MULTIPLE_VERSIONS"]);
    assert!(outcome.is_pass());
}

#[test]
fn unmapped_warning_with_exit_zero_passes_but_stays_visible() {
    let outcome = outcome(0, UNKNOWN_WARNING);
    assert_eq!(rules(&outcome), vec!["DENY_UNKNOWN"]);
    assert!(outcome.is_pass());
}

#[test]
fn informational_only_findings_with_nonzero_exit_fail() {
    let outcome = outcome(1, DUP_WARNING);
    assert!(matches!(outcome, LaneOutcome::Failed { failure: LaneFailure::Tool { .. } }));
    assert!(!outcome.is_pass());
}
