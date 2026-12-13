use serde_json::Value;
use thiserror::Error;
use titania_core::Report;

#[derive(Debug, Error)]
pub enum CsvOutputError {
    #[error("failed to parse report JSON for CSV output: {0}")]
    ParseReport(#[from] serde_json::Error),
}

pub fn render_csv_from_report_json(report_json: &str) -> Result<String, CsvOutputError> {
    let parsed: Value = serde_json::from_str(report_json)?;
    Ok(render_csv_value(&parsed))
}

pub fn render_csv_report(report: &Report) -> Result<String, CsvOutputError> {
    let value = serde_json::to_value(report)?;
    Ok(render_csv_value(&value))
}

#[must_use]
pub fn render_csv_value(report: &Value) -> String {
    let mut rows = vec![String::from("kind,lane,rule_id,effect,file,line,col,message\n")];
    let variant = report.get("variant").and_then(Value::as_str).map_or("Unknown", |v| v);
    match variant {
        "Reject" => append_reject_rows(report, &mut rows),
        "PolicyError" => append_diagnostic_rows(report, "policy_error", &mut rows),
        "InputError" => append_diagnostic_rows(report, "input_error", &mut rows),
        _ => {}
    }
    rows.concat()
}

fn append_reject_rows(report: &Value, rows: &mut Vec<String>) {
    if let Some(findings) = report.get("code_findings").and_then(Value::as_array) {
        rows.extend(findings.iter().map(row_from_finding));
    }
    if let Some(failures) = report.get("gate_failures").and_then(Value::as_array) {
        rows.extend(failures.iter().map(row_from_gate_failure));
    }
}

fn append_diagnostic_rows(report: &Value, kind: &str, rows: &mut Vec<String>) {
    let Some(diags) = report.get("diagnostics").and_then(Value::as_array) else {
        return;
    };
    rows.extend(diags.iter().map(|diag| row_from_diagnostic(diag, kind)));
}

fn row_from_finding(finding: &Value) -> String {
    let lane = finding.get("lane").and_then(Value::as_str).map_or("unknown", |v| v);
    let rule = finding.get("rule_id").and_then(Value::as_str).map_or("TITANIA_UNKNOWN_RULE", |v| v);
    let effect = finding.get("effect").and_then(Value::as_str).map_or("Reject", |v| v);
    let msg = finding.get("message").and_then(Value::as_str).map_or("finding reported", |v| v);
    let (file, row_line, col) =
        finding.get("location").map_or_else(|| (String::from("workspace"), 1, 1), extract_loc);
    format_csv_row(&[
        "finding",
        lane,
        rule,
        effect,
        &file,
        &row_line.to_string(),
        &col.to_string(),
        msg,
    ])
}

fn row_from_gate_failure(failure: &Value) -> String {
    let (tool, rule, detail) = extract_failure_fields(failure);
    format_csv_row(&["gate_failure", &tool, &rule, "Error", "workspace", "1", "1", &detail])
}

fn extract_failure_fields(failure: &Value) -> (String, String, String) {
    let Some(obj) = failure.as_object() else {
        return (String::from("gate"), String::from("TITANIA_GATE_FAILURE"), failure.to_string());
    };
    let Some((variant, payload)) = obj.iter().next() else {
        return (
            String::from("gate"),
            String::from("TITANIA_GATE_FAILURE"),
            String::from("gate failure"),
        );
    };
    let tool = payload.get("tool").and_then(Value::as_str).map_or("gate", |v| v);
    let detail = payload
        .get("reason")
        .or_else(|| payload.get("evidence"))
        .and_then(Value::as_str)
        .map_or_else(|| payload.to_string(), str::to_owned);
    (tool.to_owned(), format!("GATE_{}_{}", variant.to_ascii_uppercase(), tool), detail)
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

fn extract_loc(location: &Value) -> (String, u64, u64) {
    if let Some(span) = location.get("Span") {
        let file = span
            .get("file")
            .or_else(|| span.get("path"))
            .and_then(Value::as_str)
            .map_or("workspace", |v| v)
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
    (String::from("workspace"), 1, 1)
}

fn format_csv_row(fields: &[&str]) -> String {
    let escaped: Vec<String> = fields.iter().map(|field| escape_csv_field(field)).collect();
    let mut line = escaped.join(",");
    line.push('\n');
    line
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
