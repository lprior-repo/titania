use std::collections::BTreeMap;

use serde_json::Value;
use thiserror::Error;
use titania_core::Report;

use crate::junit::escape_xml;

#[derive(Debug, Error)]
pub enum CheckstyleOutputError {
    #[error("failed to parse report JSON for Checkstyle XML: {0}")]
    ParseReport(#[from] serde_json::Error),
}

struct CheckstyleEntry {
    line: u64,
    column: u64,
    severity: &'static str,
    message: String,
    source: String,
}

pub fn render_checkstyle_from_report_json(
    report_json: &str,
) -> Result<String, CheckstyleOutputError> {
    let parsed: Value = serde_json::from_str(report_json)?;
    Ok(render_checkstyle_value(&parsed))
}

pub fn render_checkstyle_report(report: &Report) -> Result<String, CheckstyleOutputError> {
    let value = serde_json::to_value(report)?;
    Ok(render_checkstyle_value(&value))
}

#[must_use]
pub fn render_checkstyle_value(report: &Value) -> String {
    let grouped = collect_grouped_entries(report);
    let mut chunks = vec![
        String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"),
        String::from("<checkstyle version=\"8.0\">\n"),
    ];
    for (file, entries) in &grouped {
        chunks.push(format_file_block(file, entries));
    }
    chunks.push(String::from("</checkstyle>\n"));
    chunks.concat()
}

fn format_file_block(file: &str, entries: &[CheckstyleEntry]) -> String {
    let mut parts = Vec::with_capacity(entries.len().saturating_add(2));
    parts.push(format!("  <file name=\"{}\">\n", escape_xml(file)));
    for entry in entries {
        parts.push(format!(
            "    <error line=\"{}\" column=\"{}\" severity=\"{}\" message=\"{}\" source=\"{}\"/>\n",
            entry.line,
            entry.column,
            entry.severity,
            escape_xml(&entry.message),
            escape_xml(&entry.source),
        ));
    }
    parts.push(String::from("  </file>\n"));
    parts.concat()
}

fn collect_grouped_entries(report: &Value) -> BTreeMap<String, Vec<CheckstyleEntry>> {
    let variant = report.get("variant").and_then(Value::as_str).map_or("Unknown", |v| v);
    let mut grouped: BTreeMap<String, Vec<CheckstyleEntry>> = BTreeMap::new();
    match variant {
        "Reject" => collect_reject_entries(report, &mut grouped),
        "PolicyError" => collect_diagnostic_entries(report, "TITANIA_POLICY_ERROR", &mut grouped),
        "InputError" => collect_diagnostic_entries(report, "TITANIA_INPUT_ERROR", &mut grouped),
        _ => {}
    }
    grouped
}

fn collect_reject_entries(report: &Value, grouped: &mut BTreeMap<String, Vec<CheckstyleEntry>>) {
    append_findings(report, grouped);
    append_failures(report, grouped);
}

fn append_findings(report: &Value, grouped: &mut BTreeMap<String, Vec<CheckstyleEntry>>) {
    let Some(findings) = report.get("code_findings").and_then(Value::as_array) else {
        return;
    };
    for finding in findings {
        let (file, entry) = entry_from_finding(finding);
        grouped.entry(file).or_default().push(entry);
    }
}

fn append_failures(report: &Value, grouped: &mut BTreeMap<String, Vec<CheckstyleEntry>>) {
    let Some(failures) = report.get("gate_failures").and_then(Value::as_array) else {
        return;
    };
    for failure in failures {
        let entry = entry_from_gate_failure(failure);
        grouped.entry(String::from("Cargo.toml")).or_default().push(entry);
    }
}

fn collect_diagnostic_entries(
    report: &Value,
    source: &str,
    grouped: &mut BTreeMap<String, Vec<CheckstyleEntry>>,
) {
    let Some(diags) = report.get("diagnostics").and_then(Value::as_array) else {
        return;
    };
    for diag in diags {
        push_diagnostic_entry(diag, source, grouped);
    }
}

fn push_diagnostic_entry(
    diag: &Value,
    source: &str,
    grouped: &mut BTreeMap<String, Vec<CheckstyleEntry>>,
) {
    let file = diag
        .get("file")
        .or_else(|| diag.get("path"))
        .and_then(Value::as_str)
        .map_or("Cargo.toml", |v| v)
        .to_owned();
    let message =
        diag.get("message").and_then(Value::as_str).map_or_else(|| diag.to_string(), str::to_owned);
    grouped.entry(file).or_default().push(CheckstyleEntry {
        line: 1,
        column: 1,
        severity: "error",
        message,
        source: source.to_owned(),
    });
}

fn entry_from_finding(finding: &Value) -> (String, CheckstyleEntry) {
    let source = finding
        .get("rule_id")
        .and_then(Value::as_str)
        .map_or("TITANIA_UNKNOWN_RULE", |v| v)
        .to_owned();
    let severity = match finding.get("effect").and_then(Value::as_str) {
        Some("Informational") => "info",
        _ => "error",
    };
    let message =
        finding.get("message").and_then(Value::as_str).map_or("finding reported", |v| v).to_owned();
    let (file, line, column) = finding
        .get("location")
        .map_or_else(|| (String::from("Cargo.toml"), 1, 1), extract_loc_tuple);
    (file, CheckstyleEntry { line, column, severity, message, source })
}

fn entry_from_gate_failure(failure: &Value) -> CheckstyleEntry {
    let (source, message) = extract_failure_pair(failure);
    CheckstyleEntry { line: 1, column: 1, severity: "error", message, source }
}

fn extract_failure_pair(failure: &Value) -> (String, String) {
    let Some(obj) = failure.as_object() else {
        return (String::from("TITANIA_GATE_FAILURE"), failure.to_string());
    };
    let Some((variant, payload)) = obj.iter().next() else {
        return (String::from("TITANIA_GATE_FAILURE"), String::from("gate failure"));
    };
    let tool = payload.get("tool").and_then(Value::as_str).map_or("gate", |v| v);
    let detail = payload
        .get("reason")
        .or_else(|| payload.get("evidence"))
        .and_then(Value::as_str)
        .map_or_else(|| payload.to_string(), str::to_owned);
    (format!("GATE_{}_{}", variant.to_ascii_uppercase(), tool), detail)
}

fn extract_loc_tuple(location: &Value) -> (String, u64, u64) {
    if let Some(span) = location.get("Span") {
        let file = span
            .get("file")
            .or_else(|| span.get("path"))
            .and_then(Value::as_str)
            .map_or("Cargo.toml", |v| v)
            .to_owned();
        let line = span.get("line_start").and_then(Value::as_u64).map_or(1, |v| v.max(1));
        let col = span.get("col_start").and_then(Value::as_u64).map_or(0, |v| v).saturating_add(1);
        return (file, line, col);
    }
    if let Some(manifest) = location.get("Manifest") {
        let file = manifest
            .get("file")
            .or_else(|| manifest.get("path"))
            .and_then(Value::as_str)
            .map_or("Cargo.toml", |v| v)
            .to_owned();
        return (file, 1, 1);
    }
    (String::from("Cargo.toml"), 1, 1)
}
