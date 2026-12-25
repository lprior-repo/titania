use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use thiserror::Error;
use titania_core::{GateScope, PerLaneEntry};

use crate::{
    report_shape::{ReportInputError, parse_json_input},
    text::single_line,
};

#[derive(Debug, Error)]
pub enum VerifyReceiptError {
    #[error(transparent)]
    InvalidJson(#[from] ReportInputError),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReceiptExpectations {
    pub policy: Option<String>,
    pub source: Option<String>,
    pub toolchain: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceiptVerification {
    pub valid: bool,
    pub scope: Option<String>,
    pub lane_count: usize,
    pub issues: Vec<String>,
}

pub fn verify_receipt_from_report_json(
    report_json: &str,
    expectations: &ReceiptExpectations,
) -> Result<ReceiptVerification, VerifyReceiptError> {
    let parsed = parse_json_input(report_json)?;
    Ok(verify_receipt_value(&parsed, expectations))
}

#[must_use]
pub fn verify_receipt_value(
    report: &Value,
    expectations: &ReceiptExpectations,
) -> ReceiptVerification {
    let mut issues: Vec<String> = Vec::new();
    let variant = report.get("variant").and_then(Value::as_str).map_or("Unknown", |v| v);
    if variant != "Pass" {
        issues.push(format!("report variant is `{variant}`, expected `Pass`"));
        return ReceiptVerification { valid: false, scope: None, lane_count: 0, issues };
    }
    verify_pass_body(report, &mut issues);
    let Some(receipt) = report.get("receipt").and_then(Value::as_object) else {
        issues.push(String::from("Pass report is missing `receipt` object"));
        return ReceiptVerification { valid: false, scope: None, lane_count: 0, issues };
    };
    if receipt.get("schema_version").and_then(Value::as_u64) != Some(1) {
        issues.push(String::from("receipt `schema_version` must be 1"));
    }
    let scope = receipt.get("scope").and_then(Value::as_str).map(str::to_owned);
    verify_digests(receipt, expectations, &mut issues);
    let lane_count = verify_lane_receipts(receipt.get("lanes"), &mut issues);
    verify_scope_coverage(scope.as_deref(), receipt.get("lanes"), &mut issues);
    ReceiptVerification { valid: issues.is_empty(), scope, lane_count, issues }
}

#[must_use]
pub fn verify_pass_report(
    report: &Value,
    expectations: &ReceiptExpectations,
) -> ReceiptVerification {
    let mut checked = verify_receipt_value(report, expectations);
    let Some(receipted) = report.pointer("/receipt/lanes") else {
        return checked;
    };
    match report.get("per_lane") {
        None => checked.issues.push(String::from("Pass report is missing `per_lane`")),
        Some(per_lane) if sorted_lane_names(per_lane) != sorted_lane_names(receipted) => {
            checked.issues.push(String::from("`per_lane` and the receipt list different lanes"));
        }
        Some(_) => {}
    }
    checked.valid = checked.valid && checked.issues.is_empty();
    checked
}

fn sorted_lane_names(lanes: &Value) -> Vec<Option<&str>> {
    let mut names: Vec<Option<&str>> = lanes.as_array().map_or_else(Vec::new, |entries| {
        entries.iter().map(|entry| entry.get("lane").and_then(Value::as_str)).collect()
    });
    names.sort_unstable();
    names
}

fn verify_pass_body(report: &Value, issues: &mut Vec<String>) {
    check_empty_list(report, "code_findings", "code finding", issues);
    check_empty_list(report, "gate_failures", "gate failure", issues);
    let Some(per_lane) = report.get("per_lane") else {
        return;
    };
    let Some(entries) = per_lane.as_array() else {
        issues.push(String::from("Pass report `per_lane` is not an array"));
        return;
    };
    issues.extend(entries.iter().enumerate().filter_map(|(idx, entry)| per_lane_issue(idx, entry)));
}

fn check_empty_list(report: &Value, field: &str, noun: &str, issues: &mut Vec<String>) {
    let Some(value) = report.get(field) else {
        return;
    };
    match value.as_array().map(Vec::len) {
        Some(0) => {}
        Some(1) => issues.push(format!("Pass report carries 1 {noun} in `{field}`")),
        Some(count) => issues.push(format!("Pass report carries {count} {noun}s in `{field}`")),
        None => issues.push(format!("Pass report `{field}` is not an array")),
    }
}

fn per_lane_issue(idx: usize, entry: &Value) -> Option<String> {
    match PerLaneEntry::deserialize(entry) {
        Ok(lane) if lane.outcome().is_pass() => None,
        Ok(lane) => Some(format!(
            "per_lane entry `{}` is not a passing outcome in a Pass report",
            lane.lane().name()
        )),
        Err(error) => {
            Some(format!("per_lane entry at index {idx} is not a valid lane entry: {error}"))
        }
    }
}

fn verify_digests(
    receipt: &Map<String, Value>,
    expectations: &ReceiptExpectations,
    issues: &mut Vec<String>,
) {
    check_digest_field(receipt, "source_digest", expectations.source.as_deref(), issues);
    check_digest_field(receipt, "policy_digest", expectations.policy.as_deref(), issues);
    check_digest_field(receipt, "toolchain_digest", expectations.toolchain.as_deref(), issues);
    check_digest_field(receipt, "cargo_lock_digest", None, issues);
}

fn check_digest_field(
    receipt: &Map<String, Value>,
    field: &str,
    expected: Option<&str>,
    issues: &mut Vec<String>,
) {
    let Some(val) = receipt.get(field).and_then(Value::as_str) else {
        issues.push(format!("receipt digest `{field}` is missing or not a string"));
        return;
    };
    if !is_valid_blake3_hex(val) {
        issues.push(format!("receipt digest `{field}` is not valid 64-char lowercase hex"));
        return;
    }
    if let Some(want) = expected
        && val != want
    {
        issues.push(format!("receipt digest `{field}` mismatch: expected `{want}`, found `{val}`"));
    }
}

fn verify_lane_receipts(lanes_val: Option<&Value>, issues: &mut Vec<String>) -> usize {
    let Some(lanes) = lanes_val.and_then(Value::as_array) else {
        issues.push(String::from("receipt is missing `lanes` array"));
        return 0;
    };
    if lanes.is_empty() {
        issues.push(String::from("receipt `lanes` array is empty"));
        return 0;
    }
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for (idx, lane_entry) in lanes.iter().enumerate() {
        verify_single_lane(idx, lane_entry, &mut seen, issues);
    }
    lanes.len()
}

fn verify_single_lane(
    idx: usize,
    entry: &Value,
    seen: &mut BTreeSet<String>,
    issues: &mut Vec<String>,
) {
    let Some(obj) = entry.as_object() else {
        issues.push(format!("lane receipt at index {idx} is not an object"));
        return;
    };
    let lane_name = obj.get("lane").and_then(Value::as_str).map_or("", |v| v);
    if lane_name.is_empty() {
        issues.push(format!("lane receipt at index {idx} is missing `lane` name"));
    } else if !seen.insert(lane_name.to_owned()) {
        issues.push(format!("duplicate lane receipt `{lane_name}`"));
    }
    let digest = obj.get("evidence_digest").and_then(Value::as_str).map_or("", |v| v);
    if !is_valid_blake3_hex(digest) {
        issues.push(format!("lane `{lane_name}` has invalid `evidence_digest`"));
    }
    if obj.get("clean").and_then(Value::as_bool) != Some(true) {
        issues.push(format!("lane `{lane_name}` is not marked clean in Pass receipt"));
    }
}

fn verify_scope_coverage(scope: Option<&str>, lanes_val: Option<&Value>, issues: &mut Vec<String>) {
    let Some(scope_name) = scope else {
        issues.push(String::from("receipt `scope` is missing or not a string"));
        return;
    };
    let Some(gate) = parse_gate_scope(scope_name) else {
        issues.push(format!("receipt scope `{scope_name}` is not a known gate scope"));
        return;
    };
    let Some(lanes) = lanes_val.and_then(Value::as_array) else {
        return;
    };
    let present: BTreeSet<&str> =
        lanes.iter().filter_map(|entry| entry.get("lane").and_then(Value::as_str)).collect();
    let required: BTreeSet<&str> = gate.lanes().iter().map(|lane| lane.name()).collect();
    issues.extend(
        required
            .difference(&present)
            .map(|missing| format!("receipt is missing required {scope_name} lane `{missing}`")),
    );
    issues.extend(
        present
            .difference(&required)
            .filter(|extra| !extra.is_empty())
            .map(|extra| format!("receipt lane `{extra}` is not part of the {scope_name} gate")),
    );
}

fn parse_gate_scope(name: &str) -> Option<GateScope> {
    match name {
        "Edit" => Some(GateScope::Edit),
        "Prepush" => Some(GateScope::Prepush),
        "Release" => Some(GateScope::Release),
        _ => None,
    }
}

#[must_use]
pub fn is_valid_blake3_hex(candidate: &str) -> bool {
    candidate.len() == 64
        && candidate.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[must_use]
pub fn render_verification_human(res: &ReceiptVerification) -> String {
    let status = if res.valid { "VALID" } else { "INVALID" };
    let scope = res.scope.as_deref().map_or_else(|| String::from("unknown"), single_line);
    let mut lines = vec![format!(
        "Receipt Verification: {status} (scope={scope}, lanes={}, issues={})",
        res.lane_count,
        res.issues.len()
    )];
    for issue in &res.issues {
        lines.push(format!("  - {}", single_line(issue)));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::verify_pass_body;

    fn issues(report: &serde_json::Value) -> Vec<String> {
        let mut issues = Vec::new();
        verify_pass_body(report, &mut issues);
        issues
    }

    #[test]
    fn a_pass_body_without_findings_failures_or_lanes_has_no_issues() {
        assert_eq!(issues(&json!({ "variant": "Pass" })), Vec::<String>::new());
        assert_eq!(
            issues(
                &json!({ "variant": "Pass", "code_findings": [], "gate_failures": [], "per_lane": [] })
            ),
            Vec::<String>::new()
        );
    }

    #[test]
    fn findings_and_failures_in_a_pass_body_are_counted() {
        let report = json!({
            "variant": "Pass",
            "code_findings": [{}, {}],
            "gate_failures": "boom",
            "per_lane": {}
        });
        assert_eq!(
            issues(&report),
            vec![
                String::from("Pass report carries 2 code findings in `code_findings`"),
                String::from("Pass report `gate_failures` is not an array"),
                String::from("Pass report `per_lane` is not an array"),
            ]
        );
    }

    #[test]
    fn skipped_lanes_are_passing_but_failed_lanes_are_not() {
        let report = json!({
            "variant": "Pass",
            "per_lane": [
                { "lane": "Fmt", "outcome": { "Skipped": "NotApplicable" } },
                { "lane": "Clippy", "outcome": { "Failed": { "InfraFailure": { "tool": "clippy", "reason": "crash" } } } }
            ]
        });
        assert_eq!(
            issues(&report),
            vec![String::from("per_lane entry `Clippy` is not a passing outcome in a Pass report")]
        );
    }
}
