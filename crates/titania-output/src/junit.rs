use serde_json::Value;
use thiserror::Error;
use titania_core::Report;

#[derive(Debug, Error)]
pub enum JunitOutputError {
    #[error("failed to parse report JSON for JUnit XML: {0}")]
    ParseReport(#[from] serde_json::Error),
}

pub fn render_junit_from_report_json(report_json: &str) -> Result<String, JunitOutputError> {
    let parsed: Value = serde_json::from_str(report_json)?;
    Ok(render_junit_value(&parsed))
}

pub fn render_junit_report(report: &Report) -> Result<String, JunitOutputError> {
    let value = serde_json::to_value(report)?;
    Ok(render_junit_value(&value))
}

#[must_use]
pub fn render_junit_value(report: &Value) -> String {
    let cases = collect_cases(report);
    let tests = cases.len();
    let failures =
        cases.iter().filter(|case| matches!(case.status, CaseStatus::Failure { .. })).count();
    let errors =
        cases.iter().filter(|case| matches!(case.status, CaseStatus::Error { .. })).count();
    let skipped =
        cases.iter().filter(|case| matches!(case.status, CaseStatus::Skipped { .. })).count();

    let mut chunks = Vec::with_capacity(cases.len().saturating_add(4));
    chunks.push(String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"));
    chunks.push(format!(
        "<testsuites tests=\"{tests}\" failures=\"{failures}\" errors=\"{errors}\" skipped=\"{skipped}\">\n"
    ));
    chunks.push(format!(
        "  <testsuite name=\"titania\" tests=\"{tests}\" failures=\"{failures}\" errors=\"{errors}\" skipped=\"{skipped}\">\n"
    ));
    for case in &cases {
        chunks.push(format_case(case));
    }
    chunks.push(String::from("  </testsuite>\n</testsuites>\n"));
    chunks.concat()
}

struct JunitCase {
    classname: String,
    name: String,
    status: CaseStatus,
}

enum CaseStatus {
    Passed,
    Skipped { reason: String },
    Failure { kind: String, message: String, body: String },
    Error { kind: String, message: String, body: String },
}

fn collect_cases(report: &Value) -> Vec<JunitCase> {
    let variant = report.get("variant").and_then(Value::as_str).map_or("Unknown", |v| v);
    let mut cases = Vec::new();
    if let Some(entries) = report.get("per_lane").and_then(Value::as_array) {
        cases.extend(entries.iter().map(case_from_lane_entry));
    }
    if let Some(failures) = report.get("gate_failures").and_then(Value::as_array) {
        cases.extend(failures.iter().map(case_from_gate_failure));
    }
    match variant {
        "PolicyError" => append_diagnostics(&mut cases, report, "titania.policy", "PolicyError"),
        "InputError" => append_diagnostics(&mut cases, report, "titania.input", "InputError"),
        _ => {}
    }
    cases
}

fn append_diagnostics(cases: &mut Vec<JunitCase>, report: &Value, classname: &str, kind: &str) {
    let Some(items) = report.get("diagnostics").and_then(Value::as_array) else {
        return;
    };
    cases.extend(items.iter().map(|diag| case_from_diagnostic(diag, classname, kind)));
}

fn case_from_lane_entry(entry: &Value) -> JunitCase {
    let lane_name = entry.get("lane").and_then(Value::as_str).map_or("lane", |v| v).to_owned();
    let outcome = entry.get("outcome");
    let status = outcome.map_or(CaseStatus::Passed, status_from_outcome);
    JunitCase { classname: String::from("titania.lane"), name: lane_name, status }
}

fn status_from_outcome(outcome: &Value) -> CaseStatus {
    if let Some(reason_val) = outcome.get("Skipped") {
        let reason = reason_val.as_str().map_or_else(|| reason_val.to_string(), str::to_owned);
        return CaseStatus::Skipped { reason };
    }
    if let Some(failure) = outcome.get("Failed") {
        return status_from_failure(failure);
    }
    if let Some(findings) = outcome.get("Findings").and_then(Value::as_array) {
        return status_from_findings(findings);
    }
    CaseStatus::Passed
}

fn status_from_findings(findings: &[Value]) -> CaseStatus {
    let rejecting: Vec<&Value> = findings
        .iter()
        .filter(|finding| finding.get("effect").and_then(Value::as_str) != Some("Informational"))
        .collect();
    let Some(first) = rejecting.first() else {
        return CaseStatus::Passed;
    };
    let kind = first
        .get("rule_id")
        .and_then(Value::as_str)
        .map_or("TITANIA_UNKNOWN_RULE", |v| v)
        .to_owned();
    let first_msg = first.get("message").and_then(Value::as_str).map_or("finding reported", |v| v);
    let body =
        rejecting.iter().map(|item| format_finding_line(item)).collect::<Vec<_>>().join("\n");
    CaseStatus::Failure {
        kind,
        message: format!("{} rejecting finding(s): {first_msg}", rejecting.len()),
        body,
    }
}

fn format_finding_line(finding: &Value) -> String {
    let rule_id =
        finding.get("rule_id").and_then(Value::as_str).map_or("TITANIA_UNKNOWN_RULE", |v| v);
    let msg = finding.get("message").and_then(Value::as_str).map_or("finding reported", |v| v);
    let loc = finding.get("location").map_or_else(|| String::from("workspace"), format_location);
    format!("[{rule_id}] {loc}: {msg}")
}

fn format_location(location: &Value) -> String {
    if let Some(span) = location.get("Span") {
        let path = span
            .get("file")
            .or_else(|| span.get("path"))
            .and_then(Value::as_str)
            .map_or("workspace", |v| v);
        let line = span.get("line_start").and_then(Value::as_u64).map_or(1, |v| v);
        let col = span.get("col_start").and_then(Value::as_u64).map_or(0, |v| v).saturating_add(1);
        return format!("{path}:{line}:{col}");
    }
    if let Some(manifest) = location.get("Manifest") {
        let path = manifest
            .get("file")
            .or_else(|| manifest.get("path"))
            .and_then(Value::as_str)
            .map_or("Cargo.toml", |v| v);
        return path.to_owned();
    }
    String::from("workspace")
}

fn status_from_failure(failure: &Value) -> CaseStatus {
    let Some(obj) = failure.as_object() else {
        let text = failure.to_string();
        return CaseStatus::Error {
            kind: String::from("GateFailure"),
            message: text.clone(),
            body: text,
        };
    };
    let Some((variant, payload)) = obj.iter().next() else {
        return CaseStatus::Error {
            kind: String::from("GateFailure"),
            message: String::from("gate failure"),
            body: String::from("gate failure"),
        };
    };
    let tool = payload.get("tool").and_then(Value::as_str).map_or("gate", |v| v);
    let message = payload
        .get("reason")
        .or_else(|| payload.get("evidence"))
        .and_then(Value::as_str)
        .map_or_else(|| payload.to_string(), str::to_owned);
    CaseStatus::Error { kind: format!("{variant}:{tool}"), message: message.clone(), body: message }
}

fn case_from_gate_failure(failure: &Value) -> JunitCase {
    let tool = failure
        .as_object()
        .and_then(|obj| obj.values().next())
        .and_then(|payload| payload.get("tool"))
        .and_then(Value::as_str)
        .map_or("gate", |v| v)
        .to_owned();
    JunitCase {
        classname: String::from("titania.gate"),
        name: tool,
        status: status_from_failure(failure),
    }
}

fn case_from_diagnostic(diag: &Value, classname: &str, kind: &str) -> JunitCase {
    let name = diag
        .get("file")
        .or_else(|| diag.get("path"))
        .and_then(Value::as_str)
        .map_or_else(|| kind.to_owned(), str::to_owned);
    let msg =
        diag.get("message").and_then(Value::as_str).map_or_else(|| diag.to_string(), str::to_owned);
    JunitCase {
        classname: classname.to_owned(),
        name,
        status: CaseStatus::Error { kind: kind.to_owned(), message: msg.clone(), body: msg },
    }
}

fn format_case(case: &JunitCase) -> String {
    let class_attr = escape_xml(&case.classname);
    let name_attr = escape_xml(&case.name);
    match &case.status {
        CaseStatus::Passed => {
            format!("    <testcase classname=\"{class_attr}\" name=\"{name_attr}\"/>\n")
        }
        CaseStatus::Skipped { reason } => format!(
            "    <testcase classname=\"{class_attr}\" name=\"{name_attr}\"><skipped message=\"{}\"/></testcase>\n",
            escape_xml(reason),
        ),
        CaseStatus::Failure { kind, message, body } => format!(
            "    <testcase classname=\"{class_attr}\" name=\"{name_attr}\"><failure type=\"{}\" message=\"{}\">{}</failure></testcase>\n",
            escape_xml(kind),
            escape_xml(message),
            escape_xml(body),
        ),
        CaseStatus::Error { kind, message, body } => format!(
            "    <testcase classname=\"{class_attr}\" name=\"{name_attr}\"><error type=\"{}\" message=\"{}\">{}</error></testcase>\n",
            escape_xml(kind),
            escape_xml(message),
            escape_xml(body),
        ),
    }
}

#[must_use]
pub fn escape_xml(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    raw.chars().for_each(|ch| push_escaped_xml(&mut out, ch));
    out
}

fn push_escaped_xml(out: &mut String, ch: char) {
    match ch {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '"' => out.push_str("&quot;"),
        '\'' => out.push_str("&apos;"),
        c if is_valid_xml_char(c) => out.push(c),
        _ => {}
    }
}

const fn is_valid_xml_char(ch: char) -> bool {
    matches!(ch, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}')
}
