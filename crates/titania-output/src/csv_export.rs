use std::borrow::Cow;

use serde_json::Value;
use thiserror::Error;
use titania_core::Report;

use crate::{
    place::place_of,
    report_items::{failure_title_and_detail, failure_tool, parse_for_render, report_items},
};

#[derive(Debug, Error)]
pub enum CsvOutputError {
    #[error("failed to parse report JSON for CSV output: {0}")]
    ParseReport(#[from] serde_json::Error),
}

pub fn render_csv_from_report_json(report_json: &str) -> Result<String, CsvOutputError> {
    let parsed = parse_for_render(report_json)?;
    Ok(render_csv_value(&parsed))
}

pub fn render_csv_report(report: &Report) -> Result<String, CsvOutputError> {
    let value = serde_json::to_value(report)?;
    Ok(render_csv_value(&value))
}

#[must_use]
pub fn render_csv_value(report: &Value) -> String {
    let items = report_items(report);
    let kind = items.labels.kind;
    let mut rows = vec![String::from("kind,lane,rule_id,effect,file,line,col,message\n")];
    rows.extend(items.findings.iter().map(|finding| row_from_finding(finding)));
    rows.extend(items.failures.iter().map(|failure| row_from_gate_failure(failure)));
    rows.extend(items.diagnostics.iter().map(|diag| row_from_diagnostic(diag, kind)));
    rows.concat()
}

fn row_from_finding(finding: &Value) -> String {
    let lane = finding.get("lane").and_then(Value::as_str).map_or("unknown", |v| v);
    let rule = finding.get("rule_id").and_then(Value::as_str).map_or("TITANIA_UNKNOWN_RULE", |v| v);
    let effect = finding.get("effect").and_then(Value::as_str).map_or("Reject", |v| v);
    let msg = finding.get("message").and_then(Value::as_str).map_or("finding reported", |v| v);
    let place = place_of(finding.get("location"), "workspace");
    format_csv_row(&[
        "finding",
        lane,
        rule,
        effect,
        &place.file,
        &place.line.to_string(),
        &place.col.to_string(),
        msg,
    ])
}

fn row_from_gate_failure(failure: &Value) -> String {
    let (rule, detail) = failure_title_and_detail(failure);
    let tool = failure_tool(failure);
    format_csv_row(&["gate_failure", tool, &rule, "Error", "workspace", "1", "1", &detail])
}

fn row_from_diagnostic(diag: &Value, kind: &str) -> String {
    let file = diag
        .get("file")
        .or_else(|| diag.get("path"))
        .and_then(Value::as_str)
        .map_or("workspace", |v| v);
    let msg =
        diag.get("message").and_then(Value::as_str).map_or_else(|| diag.to_string(), str::to_owned);
    format_csv_row(&[kind, "policy", kind, "Error", file, "1", "1", &msg])
}

fn format_csv_row(fields: &[&str]) -> String {
    let escaped: Vec<String> =
        fields.iter().map(|field| escape_csv_field(&defuse_formula(field))).collect();
    let mut line = escaped.join(",");
    line.push('\n');
    line
}

#[must_use]
pub fn defuse_formula(raw: &str) -> Cow<'_, str> {
    if raw.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        return Cow::Owned(format!("'{raw}"));
    }
    Cow::Borrowed(raw)
}

#[must_use]
pub fn escape_csv_field(raw: &str) -> String {
    let needs_quotes = raw.contains([',', '"', '\n', '\r']);
    if !needs_quotes {
        return raw.to_owned();
    }
    let doubled = raw.replace('"', "\"\"");
    format!("\"{doubled}\"")
}
