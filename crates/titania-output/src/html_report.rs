use std::borrow::Cow;

use serde_json::Value;
use thiserror::Error;
use titania_core::Report;

use crate::{
    place::label_of,
    report_items::{list, parse_for_render, report_items},
};

#[derive(Debug, Error)]
pub enum HtmlOutputError {
    #[error("failed to parse report JSON for HTML output: {0}")]
    ParseReport(#[from] serde_json::Error),
}

pub fn render_html_from_report_json(report_json: &str) -> Result<String, HtmlOutputError> {
    let parsed = parse_for_render(report_json)?;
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
    let items = report_items(report);
    let verdict = if variant == "Pass" && !items.has_blocker() { "pass" } else { "reject" };
    let counts = [items.findings.len(), items.failures.len(), list(report, "per_lane").len()];

    let sections = [
        render_head(variant),
        render_header(variant, verdict, scope, counts),
        render_findings_section(&items.findings),
        render_gates_section(&items.failures),
        render_diagnostics_section(&items.diagnostics),
        String::from("</main></body></html>\n"),
    ];
    sections.concat()
}

fn render_head(variant: &str) -> String {
    let escaped_variant = escape_html(variant);
    let style = "body{font-family:system-ui,-apple-system,sans-serif;margin:0;background:#f8fafc;color:#0f172a}main{max-width:1040px;margin:2rem auto;padding:0 1.25rem}header{background:#0f172a;color:#f8fafc;padding:1.5rem;border-radius:10px;margin-bottom:1.5rem}.badge{display:inline-block;padding:.25rem .65rem;border-radius:999px;font-weight:700;font-size:.8rem;background:#334155}.pass{background:#15803d}.reject{background:#b91c1c}.kpis{display:flex;gap:1rem;margin-top:1rem;flex-wrap:wrap}.kpi{background:#1e293b;padding:.75rem 1rem;border-radius:8px;min-width:120px}table{width:100%;border-collapse:collapse;background:#fff;border-radius:8px;overflow:hidden;margin:1rem 0 2rem;box-shadow:0 1px 2px rgba(0,0,0,.06)}th,td{text-align:left;padding:.65rem .8rem;border-bottom:1px solid #e2e8f0;font-size:.9rem;vertical-align:top}th{background:#f1f5f9;font-weight:600}code{background:#f1f5f9;padding:.1rem .35rem;border-radius:4px;font-size:.85rem}";
    format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'\"><title>Titania Report - {escaped_variant}</title><style>{style}</style></head><body><main>"
    )
}

fn render_header(
    variant: &str,
    verdict: &str,
    scope: &str,
    [findings_count, gate_count, lanes_count]: [usize; 3],
) -> String {
    let esc_variant = escape_html(variant);
    let esc_scope = escape_html(scope);
    format!(
        "<header><h1>Titania Quality Gate Report</h1><span class=\"badge {verdict}\">{esc_variant}</span> <span class=\"badge\">Scope: {esc_scope}</span><div class=\"kpis\"><div class=\"kpi\"><strong>{findings_count}</strong><br>Findings</div><div class=\"kpi\"><strong>{gate_count}</strong><br>Gate Failures</div><div class=\"kpi\"><strong>{lanes_count}</strong><br>Lanes</div></div></header>"
    )
}

fn render_findings_section(findings: &[&Value]) -> String {
    if findings.is_empty() {
        return String::from(
            "<section><h2>Code Findings</h2><p>No code findings reported.</p></section>",
        );
    }
    let rows: String = findings.iter().map(|finding| render_finding_row(finding)).collect();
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
    let loc = escape_html(&label_of(finding.get("location")));
    let msg = escape_html(
        finding.get("message").and_then(Value::as_str).map_or("finding reported", |v| v),
    );
    format!(
        "<tr><td>{lane}</td><td><code>{rule}</code></td><td>{effect}</td><td><code>{loc}</code></td><td>{msg}</td></tr>"
    )
}

fn render_gates_section(failures: &[&Value]) -> String {
    if failures.is_empty() {
        return String::new();
    }
    let rows: String = failures.iter().map(|failure| render_gate_row(failure)).collect();
    format!(
        "<section><h2>Gate Failures</h2><table><thead><tr><th>Failure</th></tr></thead><tbody>{rows}</tbody></table></section>"
    )
}

fn render_gate_row(failure: &Value) -> String {
    let text = escape_html(&failure.to_string());
    format!("<tr><td><code>{text}</code></td></tr>")
}

fn render_diagnostics_section(diags: &[Cow<'_, Value>]) -> String {
    if diags.is_empty() {
        return String::new();
    }
    let rows: String = diags.iter().map(|diag| render_diagnostic_row(diag)).collect();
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
