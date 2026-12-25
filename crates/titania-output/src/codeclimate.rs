use serde::Serialize;
use serde_json::Value;
use thiserror::Error;
use titania_core::{Digest, Report};

use crate::{
    place::place_of,
    report_items::{failure_title_and_detail, parse_for_render, report_items},
};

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
    let parsed = parse_for_render(report_json)?;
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
    let items = report_items(report);
    let rule = items.labels.rule;
    let findings = items.findings.iter().map(|finding| issue_from_finding(finding));
    let failures = items.failures.iter().map(|failure| issue_from_gate_failure(failure));
    let diagnostics = items.diagnostics.iter().map(|diag| issue_from_diagnostic(diag, rule));
    findings.chain(failures).chain(diagnostics).collect()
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
    let place = place_of(finding.get("location"), "Cargo.toml");
    let line = u32::try_from(place.line).map_or(u32::MAX, |line| line);
    build_issue(check_name, description, severity, place.file, line)
}

fn issue_from_gate_failure(failure: &Value) -> CodeClimateIssue {
    let (check_name, description) = failure_title_and_detail(failure);
    build_issue(&check_name, &description, "blocker", String::from("Cargo.toml"), 1)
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
