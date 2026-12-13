use serde::Serialize;
use serde_json::Value;
use thiserror::Error;
use titania_core::{Digest, Report};

#[derive(Debug, Error)]
pub enum CodeClimateError {
    #[error("failed to parse report JSON for CodeClimate output: {0}")]
    ParseReport(#[from] serde_json::Error),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CodeClimateLines {
    pub begin: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CodeClimateLocation {
    pub path: String,
    pub lines: CodeClimateLines,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CodeClimateIssue {
    pub description: String,
    pub check_name: String,
    pub fingerprint: String,
    pub severity: String,
    pub location: CodeClimateLocation,
}

pub fn render_codeclimate_from_report_json(report_json: &str) -> Result<String, CodeClimateError> {
    let parsed: Value = serde_json::from_str(report_json)?;
    let issues = build_codeclimate_issues(&parsed);
    Ok(serde_json::to_string_pretty(&issues)?)
}

pub fn render_codeclimate_report(report: &Report) -> Result<String, CodeClimateError> {
    let value = serde_json::to_value(report)?;
    let issues = build_codeclimate_issues(&value);
    Ok(serde_json::to_string_pretty(&issues)?)
}

#[must_use]
pub fn build_codeclimate_issues(report: &Value) -> Vec<CodeClimateIssue> {
    let variant = report.get("variant").and_then(Value::as_str).map_or("Unknown", |v| v);
    match variant {
        "Reject" => collect_reject_issues(report),
        "PolicyError" => collect_diagnostic_issues(report, "TITANIA_POLICY_ERROR"),
        "InputError" => collect_diagnostic_issues(report, "TITANIA_INPUT_ERROR"),
        _ => Vec::new(),
    }
}

fn collect_reject_issues(report: &Value) -> Vec<CodeClimateIssue> {
    let findings = report
        .get("code_findings")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |items| items.iter().map(issue_from_finding).collect());
    let failures = report
        .get("gate_failures")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |items| items.iter().map(issue_from_gate_failure).collect());
    findings.into_iter().chain(failures).collect()
}

fn collect_diagnostic_issues(report: &Value, check_name: &str) -> Vec<CodeClimateIssue> {
    report.get("diagnostics").and_then(Value::as_array).map_or_else(Vec::new, |items| {
        items.iter().map(|diag| issue_from_diagnostic(diag, check_name)).collect()
    })
}

fn issue_from_finding(finding: &Value) -> CodeClimateIssue {
    let check_name =
        finding.get("rule_id").and_then(Value::as_str).map_or("TITANIA_UNKNOWN_RULE", |v| v);
    let description =
        finding.get("message").and_then(Value::as_str).map_or("finding reported", |v| v);
    let severity = match finding.get("effect").and_then(Value::as_str) {
        Some("Informational") => "info",
        _ => "major",
    };
    let (path, line) =
        finding.get("location").map_or_else(|| (String::from("Cargo.toml"), 1), extract_location);
    build_issue(check_name, description, severity, path, line)
}

fn issue_from_gate_failure(failure: &Value) -> CodeClimateIssue {
    let (check_name, description) = extract_failure_parts(failure);
    build_issue(&check_name, &description, "blocker", String::from("Cargo.toml"), 1)
}

fn extract_failure_parts(failure: &Value) -> (String, String) {
    let Some(obj) = failure.as_object() else {
        return (String::from("TITANIA_GATE_FAILURE"), failure.to_string());
    };
    let Some((variant, payload)) = obj.iter().next() else {
        return (String::from("TITANIA_GATE_FAILURE"), String::from("gate failure"));
    };
    let tool = payload.get("tool").and_then(Value::as_str).map_or("gate", |v| v);
    let description = payload
        .get("reason")
        .or_else(|| payload.get("evidence"))
        .and_then(Value::as_str)
        .map_or_else(|| payload.to_string(), str::to_owned);
    (format!("GATE_{}_{}", variant.to_ascii_uppercase(), tool), description)
}

fn issue_from_diagnostic(diag: &Value, check_name: &str) -> CodeClimateIssue {
    let description =
        diag.get("message").and_then(Value::as_str).map_or_else(|| diag.to_string(), str::to_owned);
    let path = diag
        .get("file")
        .or_else(|| diag.get("path"))
        .and_then(Value::as_str)
        .map_or("Cargo.toml", |v| v)
        .to_owned();
    build_issue(check_name, &description, "blocker", path, 1)
}

fn extract_location(location: &Value) -> (String, u32) {
    if let Some(span) = location.get("Span") {
        let path = span
            .get("file")
            .or_else(|| span.get("path"))
            .and_then(Value::as_str)
            .map_or("Cargo.toml", |v| v)
            .to_owned();
        let line = span
            .get("line_start")
            .and_then(Value::as_u64)
            .map_or(1, |n| u32::try_from(n).map_or(1, |v| v.max(1)));
        return (path, line);
    }
    if let Some(manifest) = location.get("Manifest") {
        let path = manifest
            .get("file")
            .or_else(|| manifest.get("path"))
            .and_then(Value::as_str)
            .map_or("Cargo.toml", |v| v)
            .to_owned();
        return (path, 1);
    }
    (String::from("Cargo.toml"), 1)
}

fn build_issue(
    check_name: &str,
    description: &str,
    severity: &str,
    path: String,
    line: u32,
) -> CodeClimateIssue {
    let key = format!("{check_name}\0{path}\0{line}\0{description}");
    let fingerprint = Digest::from_bytes(key.as_bytes()).as_hex().to_owned();
    CodeClimateIssue {
        description: description.to_owned(),
        check_name: check_name.to_owned(),
        fingerprint,
        severity: severity.to_owned(),
        location: CodeClimateLocation { path, lines: CodeClimateLines { begin: line } },
    }
}
