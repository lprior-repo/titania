use std::collections::BTreeMap;

use serde_json::Value;
use thiserror::Error;
use titania_core::Report;

use crate::{
    junit::escape_xml,
    place::place_of,
    report_items::{failure_title_and_detail, parse_for_render, report_items},
};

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
    let parsed = parse_for_render(report_json)?;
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
    let items = report_items(report);
    let mut grouped: BTreeMap<String, Vec<CheckstyleEntry>> = BTreeMap::new();
    for finding in &items.findings {
        let (file, entry) = entry_from_finding(finding);
        grouped.entry(file).or_default().push(entry);
    }
    for failure in &items.failures {
        let entry = entry_from_gate_failure(failure);
        grouped.entry(String::from("Cargo.toml")).or_default().push(entry);
    }
    for diag in &items.diagnostics {
        push_diagnostic_entry(diag, items.labels.rule, &mut grouped);
    }
    grouped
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
    let place = place_of(finding.get("location"), "Cargo.toml");
    (place.file, CheckstyleEntry { line: place.line, column: place.col, severity, message, source })
}

fn entry_from_gate_failure(failure: &Value) -> CheckstyleEntry {
    let (source, message) = failure_title_and_detail(failure);
    CheckstyleEntry { line: 1, column: 1, severity: "error", message, source }
}
