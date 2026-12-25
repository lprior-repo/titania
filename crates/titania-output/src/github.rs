use serde_json::Value;
use thiserror::Error;
use titania_core::Report;

use crate::{
    report_items::{failure_title_and_detail, parse_for_render, report_items},
    text::is_hidden_char,
};

#[derive(Debug, Error)]
pub enum GithubOutputError {
    #[error("failed to parse report JSON for GitHub annotations: {0}")]
    ParseReport(#[from] serde_json::Error),
}

pub fn render_github_from_report_json(report_json: &str) -> Result<String, GithubOutputError> {
    let parsed = parse_for_render(report_json)?;
    Ok(render_github_value(&parsed))
}

pub fn render_github_report(report: &Report) -> Result<String, GithubOutputError> {
    let value = serde_json::to_value(report)?;
    Ok(render_github_value(&value))
}

#[must_use]
pub fn render_github_value(report: &Value) -> String {
    let items = report_items(report);
    let rule = items.labels.rule;
    let findings = items.findings.iter().map(|finding| format_finding(finding));
    let failures = items.failures.iter().map(|failure| format_gate_failure(failure));
    let diagnostics = items.diagnostics.iter().map(|diag| format_diagnostic(diag, rule));
    findings.chain(failures).chain(diagnostics).map(|line| line + "\n").collect()
}

fn format_finding(finding: &Value) -> String {
    let level = match finding.get("effect").and_then(Value::as_str) {
        Some("Informational") => "notice",
        _ => "error",
    };
    let rule_id =
        finding.get("rule_id").and_then(Value::as_str).map_or("TITANIA_UNKNOWN_RULE", |v| v);
    let message = finding.get("message").and_then(Value::as_str).map_or("finding reported", |v| v);
    let props = finding.get("location").map_or_else(
        || format!("title={}", escape_property(rule_id)),
        |loc| location_props(loc, rule_id),
    );
    format!("::{level} {props}::{}", escape_data(message))
}

fn format_gate_failure(failure: &Value) -> String {
    let (title, detail) = failure_title_and_detail(failure);
    format!("::error title={}::{}", escape_property(&title), escape_data(&detail))
}

fn format_diagnostic(diag: &Value, default_title: &str) -> String {
    let title = escape_property(default_title);
    let msg =
        diag.get("message").and_then(Value::as_str).map_or_else(|| diag.to_string(), str::to_owned);
    let escaped_msg = escape_data(&msg);
    diag.get("file").or_else(|| diag.get("path")).and_then(Value::as_str).map_or_else(
        || format!("::error title={title}::{escaped_msg}"),
        |path| format!("::error file={},title={title}::{escaped_msg}", escape_property(path)),
    )
}

fn location_props(location: &Value, rule_id: &str) -> String {
    let prefix = location.get("Span").map_or_else(
        || location.get("Manifest").map_or_else(String::new, manifest_props),
        span_props,
    );
    format!("{prefix}title={}", escape_property(rule_id))
}

fn span_props(span: &Value) -> String {
    let path =
        span.get("file").or_else(|| span.get("path")).and_then(Value::as_str).map_or("", |v| v);
    let line_start = span.get("line_start").and_then(Value::as_u64).map_or(1, |v| v.max(1));
    let line_end =
        span.get("line_end").and_then(Value::as_u64).map_or(line_start, |v| v.max(line_start));
    let col_start =
        span.get("col_start").and_then(Value::as_u64).map_or(0, |v| v).saturating_add(1);
    let col_end = span
        .get("col_end")
        .and_then(Value::as_u64)
        .map_or(0, |v| v)
        .saturating_add(1)
        .max(col_start);
    format!(
        "file={},line={line_start},endLine={line_end},col={col_start},endColumn={col_end},",
        escape_property(path),
    )
}

fn manifest_props(manifest: &Value) -> String {
    let path = manifest
        .get("file")
        .or_else(|| manifest.get("path"))
        .and_then(Value::as_str)
        .map_or("", |v| v);
    if path.is_empty() {
        return String::new();
    }
    format!("file={},", escape_property(path))
}

#[must_use]
pub fn escape_data(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    raw.chars().for_each(|ch| push_escaped_data(&mut out, ch));
    out
}

fn push_escaped_data(out: &mut String, ch: char) {
    match ch {
        '%' => out.push_str("%25"),
        '\r' => out.push_str("%0D"),
        '\n' => out.push_str("%0A"),
        '\t' => out.push('\t'),
        other if is_hidden_char(other) => out.push(' '),
        other => out.push(other),
    }
}

#[must_use]
pub fn escape_property(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    raw.chars().for_each(|ch| push_escaped_property(&mut out, ch));
    out
}

fn push_escaped_property(out: &mut String, ch: char) {
    match ch {
        '%' => out.push_str("%25"),
        '\r' => out.push_str("%0D"),
        '\n' => out.push_str("%0A"),
        ':' => out.push_str("%3A"),
        ',' => out.push_str("%2C"),
        '\t' => out.push('\t'),
        other if is_hidden_char(other) => out.push(' '),
        other => out.push(other),
    }
}
