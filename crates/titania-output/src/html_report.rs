use serde_json::Value;
use thiserror::Error;
use titania_core::Report;

#[derive(Debug, Error)]
pub enum HtmlOutputError {
    #[error("failed to parse report JSON for HTML output: {0}")]
    ParseReport(#[from] serde_json::Error),
}

pub fn render_html_from_report_json(report_json: &str) -> Result<String, HtmlOutputError> {
    let parsed: Value = serde_json::from_str(report_json)?;
    Ok(render_html_value(&parsed))
}

pub fn render_html_report(report: &Report) -> Result<String, HtmlOutputError> {
    let value = serde_json::to_value(report)?;
    Ok(render_html_value(&value))
}

#[must_use]
pub fn render_html_value(report: &Value) -> String {
    let variant = report.get("variant").and_then(Value::as_str).map_or("Unknown", |v| v);
    let scope = report.get("scope").and_then(Value::as_str).map_or("unknown", |v| v);
    let findings_count = report.get("code_findings").and_then(Value::as_array).map_or(0, Vec::len);
    let gate_count = report.get("gate_failures").and_then(Value::as_array).map_or(0, Vec::len);
    let lanes_count = report.get("per_lane").and_then(Value::as_array).map_or(0, Vec::len);

    let sections = [
        render_head(variant),
        render_header(variant, scope, findings_count, gate_count, lanes_count),
        render_findings_section(report),
        render_gates_section(report),
        render_diagnostics_section(report),
        String::from("</main></body></html>\n"),
    ];
    sections.concat()
}

fn render_head(variant: &str) -> String {
    let escaped_variant = escape_html(variant);
    let style = "body{font-family:system-ui,-apple-system,sans-serif;margin:0;background:#f8fafc;color:#0f172a}main{max-width:1040px;margin:2rem auto;padding:0 1.25rem}header{background:#0f172a;color:#f8fafc;padding:1.5rem;border-radius:10px;margin-bottom:1.5rem}.badge{display:inline-block;padding:.25rem .65rem;border-radius:999px;font-weight:700;font-size:.8rem;background:#334155}.pass{background:#15803d}.reject{background:#b91c1c}.kpis{display:flex;gap:1rem;margin-top:1rem;flex-wrap:wrap}.kpi{background:#1e293b;padding:.75rem 1rem;border-radius:8px;min-width:120px}table{width:100%;border-collapse:collapse;background:#fff;border-radius:8px;overflow:hidden;margin:1rem 0 2rem;box-shadow:0 1px 2px rgba(0,0,0,.06)}th,td{text-align:left;padding:.65rem .8rem;border-bottom:1px solid #e2e8f0;font-size:.9rem;vertical-align:top}th{background:#f1f5f9;font-weight:600}code{background:#f1f5f9;padding:.1rem .35rem;border-radius:4px;font-size:.85rem}";
    format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>Titania Report - {escaped_variant}</title><style>{style}</style></head><body><main>"
    )
}

fn render_header(
    variant: &str,
    scope: &str,
    findings_count: usize,
    gate_count: usize,
    lanes_count: usize,
) -> String {
    let badge_class = match variant {
        "Pass" => "badge pass",
        "Reject" | "PolicyError" | "InputError" => "badge reject",
        _ => "badge",
    };
    let esc_variant = escape_html(variant);
    let esc_scope = escape_html(scope);
    format!(
        "<header><h1>Titania Quality Gate Report</h1><span class=\"{badge_class}\">{esc_variant}</span> <span class=\"badge\">Scope: {esc_scope}</span><div class=\"kpis\"><div class=\"kpi\"><strong>{findings_count}</strong><br>Findings</div><div class=\"kpi\"><strong>{gate_count}</strong><br>Gate Failures</div><div class=\"kpi\"><strong>{lanes_count}</strong><br>Lanes</div></div></header>"
    )
}

fn render_findings_section(report: &Value) -> String {
    let Some(findings) = report.get("code_findings").and_then(Value::as_array) else {
        return String::new();
    };
    if findings.is_empty() {
        return String::from(
            "<section><h2>Code Findings</h2><p>No code findings reported.</p></section>",
        );
    }
    let rows: String = findings.iter().map(render_finding_row).collect();
    format!(
        "<section><h2>Code Findings</h2><table><thead><tr><th>Lane</th><th>Rule</th><th>Effect</th><th>Location</th><th>Message</th></tr></thead><tbody>{rows}</tbody></table></section>"
    )
}

fn render_finding_row(finding: &Value) -> String {
    let lane = escape_html(finding.get("lane").and_then(Value::as_str).map_or("unknown", |v| v));
    let rule = escape_html(
        finding.get("rule_id").and_then(Value::as_str).map_or("TITANIA_UNKNOWN_RULE", |v| v),
    );
    let effect = escape_html(finding.get("effect").and_then(Value::as_str).map_or("Reject", |v| v));
    let loc = escape_html(&format_location(finding.get("location")));
    let msg = escape_html(
        finding.get("message").and_then(Value::as_str).map_or("finding reported", |v| v),
    );
    format!(
        "<tr><td>{lane}</td><td><code>{rule}</code></td><td>{effect}</td><td><code>{loc}</code></td><td>{msg}</td></tr>"
    )
}

fn render_gates_section(report: &Value) -> String {
    let Some(failures) = report.get("gate_failures").and_then(Value::as_array) else {
        return String::new();
    };
    if failures.is_empty() {
        return String::new();
    }
    let rows: String = failures.iter().map(render_gate_row).collect();
    format!(
        "<section><h2>Gate Failures</h2><table><thead><tr><th>Failure</th></tr></thead><tbody>{rows}</tbody></table></section>"
    )
}

fn render_gate_row(failure: &Value) -> String {
    let text = escape_html(&failure.to_string());
    format!("<tr><td><code>{text}</code></td></tr>")
}

fn render_diagnostics_section(report: &Value) -> String {
    let Some(diags) = report.get("diagnostics").and_then(Value::as_array) else {
        return String::new();
    };
    if diags.is_empty() {
        return String::new();
    }
    let rows: String = diags.iter().map(render_diagnostic_row).collect();
    format!(
        "<section><h2>Diagnostics</h2><table><thead><tr><th>Diagnostic</th></tr></thead><tbody>{rows}</tbody></table></section>"
    )
}

fn render_diagnostic_row(diag: &Value) -> String {
    let msg =
        diag.get("message").and_then(Value::as_str).map_or_else(|| diag.to_string(), str::to_owned);
    let escaped = escape_html(&msg);
    format!("<tr><td>{escaped}</td></tr>")
}

fn format_location(location: Option<&Value>) -> String {
    let Some(loc) = location else {
        return String::from("workspace");
    };
    if let Some(span) = loc.get("Span") {
        let file = span
            .get("file")
            .or_else(|| span.get("path"))
            .and_then(Value::as_str)
            .map_or("workspace", |v| v);
        let line = span.get("line_start").and_then(Value::as_u64).map_or(1, |v| v.max(1));
        let col = span.get("col_start").and_then(Value::as_u64).map_or(0, |v| v).saturating_add(1);
        return format!("{file}:{line}:{col}");
    }
    if let Some(manifest) = loc.get("Manifest") {
        return manifest
            .get("file")
            .or_else(|| manifest.get("path"))
            .and_then(Value::as_str)
            .map_or("Cargo.toml", |v| v)
            .to_owned();
    }
    String::from("workspace")
}

#[must_use]
pub fn escape_html(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            other => out.push(other),
        }
    }
    out
}
