use serde_json::Value;
use thiserror::Error;
use titania_core::Report;

#[derive(Debug, Error)]
pub enum MarkdownOutputError {
    #[error("failed to parse report JSON for Markdown output: {0}")]
    ParseReport(#[from] serde_json::Error),
}

pub fn render_markdown_from_report_json(report_json: &str) -> Result<String, MarkdownOutputError> {
    let parsed: Value = serde_json::from_str(report_json)?;
    Ok(render_markdown_value(&parsed))
}

pub fn render_markdown_report(report: &Report) -> Result<String, MarkdownOutputError> {
    let value = serde_json::to_value(report)?;
    Ok(render_markdown_value(&value))
}

#[must_use]
pub fn render_markdown_value(report: &Value) -> String {
    let variant = report.get("variant").and_then(Value::as_str).map_or("Unknown", |v| v);
    let scope = report.get("scope").and_then(Value::as_str).map_or("unknown", |v| v);
    let mut sections =
        vec![format!("## Titania Quality Gate: {variant}\n\n- **Scope**: `{scope}`\n")];
    if let Some(lanes) = render_lanes_table(report) {
        sections.push(lanes);
    }
    if let Some(findings) = render_findings_section(report) {
        sections.push(findings);
    }
    if let Some(failures) = render_failures_section(report) {
        sections.push(failures);
    }
    if let Some(diags) = render_diagnostics_section(report) {
        sections.push(diags);
    }
    sections.join("\n")
}

fn render_lanes_table(report: &Value) -> Option<String> {
    let entries = report.get("per_lane").and_then(Value::as_array)?;
    if entries.is_empty() {
        return None;
    }
    let mut lines = Vec::with_capacity(entries.len().saturating_add(3));
    lines.push(String::from("### Lanes\n\n| Lane | Status |\n| --- | --- |\n"));
    for entry in entries {
        let lane = entry.get("lane").and_then(Value::as_str).map_or("lane", |v| v);
        let status = summarize_outcome(entry.get("outcome"));
        lines.push(format!("| `{}` | {} |\n", escape_cell(lane), escape_cell(&status)));
    }
    Some(lines.concat())
}

fn summarize_outcome(outcome: Option<&Value>) -> String {
    let Some(value) = outcome else {
        return String::from("Clean");
    };
    if value.get("Clean").is_some() {
        return String::from("Clean");
    }
    if let Some(reason) = value.get("Skipped") {
        let label = reason.as_str().map_or_else(|| reason.to_string(), str::to_owned);
        return format!("Skipped ({label})");
    }
    if value.get("Failed").is_some() {
        return String::from("Failed");
    }
    if let Some(items) = value.get("Findings").and_then(Value::as_array) {
        return format!("Findings ({})", items.len());
    }
    String::from("Unknown")
}

fn render_findings_section(report: &Value) -> Option<String> {
    let findings = report.get("code_findings").and_then(Value::as_array)?;
    if findings.is_empty() {
        return None;
    }
    let mut lines = Vec::with_capacity(findings.len().saturating_add(2));
    lines.push(format!(
        "### Findings ({})\n\n| Rule | Effect | Location | Message |\n| --- | --- | --- | --- |\n",
        findings.len()
    ));
    for finding in findings {
        lines.push(format_finding_row(finding));
    }
    Some(lines.concat())
}

fn format_finding_row(finding: &Value) -> String {
    let rule = finding.get("rule_id").and_then(Value::as_str).map_or("UNKNOWN", |v| v);
    let effect = finding.get("effect").and_then(Value::as_str).map_or("Reject", |v| v);
    let msg = finding.get("message").and_then(Value::as_str).map_or("finding reported", |v| v);
    let loc = finding.get("location").map_or_else(|| String::from("workspace"), format_location);
    format!(
        "| `{}` | {} | `{}` | {} |\n",
        escape_cell(rule),
        escape_cell(effect),
        escape_cell(&loc),
        escape_cell(msg),
    )
}

fn render_failures_section(report: &Value) -> Option<String> {
    let failures = report.get("gate_failures").and_then(Value::as_array)?;
    if failures.is_empty() {
        return None;
    }
    let mut lines = Vec::with_capacity(failures.len().saturating_add(1));
    lines.push(format!("### Gate Failures ({})\n\n", failures.len()));
    for failure in failures {
        lines.push(format_failure_item(failure));
    }
    Some(lines.concat())
}

fn format_failure_item(failure: &Value) -> String {
    let Some(obj) = failure.as_object() else {
        return format!("- {}\n", escape_cell(&failure.to_string()));
    };
    let Some((variant, payload)) = obj.iter().next() else {
        return String::from("- Gate failure\n");
    };
    let tool = payload.get("tool").and_then(Value::as_str).map_or("gate", |v| v);
    let detail = payload
        .get("reason")
        .or_else(|| payload.get("evidence"))
        .and_then(Value::as_str)
        .map_or_else(|| payload.to_string(), str::to_owned);
    format!("- **{}** (`{}`): {}\n", escape_cell(variant), escape_cell(tool), escape_cell(&detail))
}

fn render_diagnostics_section(report: &Value) -> Option<String> {
    let diags = report.get("diagnostics").and_then(Value::as_array)?;
    if diags.is_empty() {
        return None;
    }
    let mut lines = Vec::with_capacity(diags.len().saturating_add(1));
    lines.push(format!("### Diagnostics ({})\n\n", diags.len()));
    for diag in diags {
        lines.push(format_diag_item(diag));
    }
    Some(lines.concat())
}

fn format_diag_item(diag: &Value) -> String {
    let msg =
        diag.get("message").and_then(Value::as_str).map_or_else(|| diag.to_string(), str::to_owned);
    let file = diag.get("file").or_else(|| diag.get("path")).and_then(Value::as_str);
    file.map_or_else(
        || format!("- {}\n", escape_cell(&msg)),
        |path| format!("- `{}`: {}\n", escape_cell(path), escape_cell(&msg)),
    )
}

fn format_location(location: &Value) -> String {
    if let Some(span) = location.get("Span") {
        let file = span
            .get("file")
            .or_else(|| span.get("path"))
            .and_then(Value::as_str)
            .map_or("workspace", |v| v);
        let line = span.get("line_start").and_then(Value::as_u64).map_or(1, |v| v);
        let col = span.get("col_start").and_then(Value::as_u64).map_or(0, |v| v).saturating_add(1);
        return format!("{file}:{line}:{col}");
    }
    if let Some(manifest) = location.get("Manifest") {
        let file = manifest
            .get("file")
            .or_else(|| manifest.get("path"))
            .and_then(Value::as_str)
            .map_or("Cargo.toml", |v| v);
        return file.to_owned();
    }
    String::from("workspace")
}

#[must_use]
pub fn escape_cell(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        push_escaped_cell(&mut out, ch);
    }
    out
}

fn push_escaped_cell(out: &mut String, ch: char) {
    match ch {
        '|' => out.push_str("\\|"),
        '\r' | '\n' => out.push(' '),
        '`' => out.push('\''),
        other => out.push(other),
    }
}
