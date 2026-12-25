use serde_json::Value;
use titania_core::LaneFailure;

use crate::{Finding, FindingSpan, LaneReport, RuleId};

const TOOL: &str = "cargo clippy";
const CLIPPY_UNKNOWN: &str = "CLIPPY_UNKNOWN";
const CLIPPY_MALFORMED_OUTPUT: &str = "CLIPPY_MALFORMED_OUTPUT";
const RUSTC_UNKNOWN: &str = "RUSTC_UNKNOWN";
const RUSTC_UNKNOWN_LINTS: &str = "RUSTC_UNKNOWN_LINTS";
const RUSTC_ERROR: &str = "RUSTC_ERROR";
const MAX_REPORTED_MALFORMED_LINES: usize = 8;
const MAX_EXPANSION_DEPTH: usize = 8;

#[derive(Debug, Clone)]
pub enum ClippyNormalization {
    Findings(LaneReport),
    SuspiciousFailure(LaneFailure),
}

impl ClippyNormalization {
    #[must_use]
    pub fn is_clean(&self) -> bool {
        matches!(self, Self::Findings(report) if report.is_clean())
    }

    #[must_use]
    pub fn findings(&self) -> &[Finding] {
        match self {
            Self::Findings(report) => report.findings(),
            Self::SuspiciousFailure(_) => &[],
        }
    }

    #[must_use]
    pub fn finding_count(&self) -> usize {
        self.findings().len()
    }

    #[must_use]
    pub fn render(&self) -> String {
        match self {
            Self::Findings(report) => report.render(),
            Self::SuspiciousFailure(failure) => format!("{TOOL}: {failure:?}\n"),
        }
    }

    #[must_use]
    pub const fn failure(&self) -> Option<&LaneFailure> {
        match self {
            Self::Findings(_) => None,
            Self::SuspiciousFailure(failure) => Some(failure),
        }
    }
}

#[must_use]
pub fn normalize_clippy_jsonl(input: &str) -> ClippyNormalization {
    input.lines().enumerate().fold(NormalizerState::default(), NormalizerState::feed).finish()
}

#[derive(Debug, Default)]
struct NormalizerState {
    report: LaneReport,
    malformed_lines: Vec<usize>,
}

impl NormalizerState {
    fn feed(self, (index, line): (usize, &str)) -> Self {
        match line.trim() {
            "" => self,
            trimmed => self.feed_json(index.saturating_add(1), trimmed),
        }
    }

    fn feed_json(mut self, line_number: usize, line: &str) -> Self {
        match serde_json::from_str::<Value>(line) {
            Ok(value) => self.record_value(&value),
            Err(_) => self.malformed_lines.push(line_number),
        }
        self
    }

    fn record_value(&mut self, value: &Value) {
        self.report.extend_finding(
            ClippyDiagnostic::from_value(value).map(ClippyDiagnostic::into_finding),
        );
    }

    fn finish(self) -> ClippyNormalization {
        finalize(self.report, &self.malformed_lines)
    }
}

fn finalize(mut report: LaneReport, malformed_lines: &[usize]) -> ClippyNormalization {
    if malformed_lines.is_empty() {
        return ClippyNormalization::Findings(report);
    }
    if report.is_clean() {
        return ClippyNormalization::SuspiciousFailure(suspicious_failure(malformed_lines));
    }
    report.extend_finding(malformed_finding(malformed_lines));
    ClippyNormalization::Findings(report)
}

fn malformed_evidence(lines: &[usize]) -> String {
    let listed = lines
        .iter()
        .take(MAX_REPORTED_MALFORMED_LINES)
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    let total = lines.len();
    let omitted = total.saturating_sub(MAX_REPORTED_MALFORMED_LINES);
    format!("malformed clippy JSON lines: {total} (1-based line numbers: {listed}; {omitted} more)")
}

fn malformed_finding(lines: &[usize]) -> Option<Finding> {
    let Ok(rule) = RuleId::new(CLIPPY_MALFORMED_OUTPUT) else {
        return None;
    };
    Some(Finding::new(rule, TOOL, 0, malformed_evidence(lines)))
}

fn suspicious_failure(lines: &[usize]) -> LaneFailure {
    LaneFailure::Suspicious { tool: TOOL.to_owned(), evidence: malformed_evidence(lines) }
}

#[derive(Debug)]
struct ClippyDiagnostic {
    rule: RuleId,
    path: String,
    line: u32,
    span: Option<FindingSpan>,
    message: String,
}

impl ClippyDiagnostic {
    fn from_value(value: &Value) -> Option<Self> {
        let message = compiler_message(value)?;
        reportable_level(message).then_some(())?;
        let code = lint_code(message);
        let rule = rule_for_diagnostic(code, message)?;
        let site = reporting_span(message);
        let (path, line) = site.map_or_else(default_location, span_location);
        let span = site.and_then(full_span);
        Some(Self { rule, path, line, span, message: message_text(message, code) })
    }

    fn into_finding(self) -> Finding {
        let finding = Finding::new(self.rule, self.path, self.line, self.message);
        match self.span {
            Some(span) => finding.with_span(span),
            None => finding,
        }
    }
}

fn compiler_message(value: &Value) -> Option<&Value> {
    is_compiler_message(value)
        .then_some(())
        .and_then(|()| value.get("message").or_else(|| value.get("compiler_message")))
}

fn is_compiler_message(value: &Value) -> bool {
    value.get("reason").and_then(Value::as_str) == Some("compiler-message")
}

fn reportable_level(message: &Value) -> bool {
    !matches!(diagnostic_level(message), Some("note" | "help" | "failure-note"))
}

fn diagnostic_level(message: &Value) -> Option<&str> {
    message
        .get("level")
        .and_then(Value::as_str)
        .or_else(|| message.pointer("/code/severity").and_then(Value::as_str))
}

fn lint_code(message: &Value) -> Option<&str> {
    message.pointer("/code/code").and_then(Value::as_str)
}

fn rule_for_diagnostic(code: Option<&str>, message: &Value) -> Option<RuleId> {
    let name = code.map_or_else(|| codeless_error_rule(message), |c| Some(rule_for_code(c)))?;
    let Ok(rule) = RuleId::new(&name).or_else(|_| RuleId::new(RUSTC_UNKNOWN)) else {
        return None;
    };
    Some(rule)
}

fn codeless_error_rule(message: &Value) -> Option<String> {
    let is_error = diagnostic_level(message) != Some("warning");
    (is_error && !is_summary_message(message)).then(|| RUSTC_ERROR.to_owned())
}

fn is_summary_message(message: &Value) -> bool {
    primary_span(message).is_none()
        && message.get("message").and_then(Value::as_str).is_some_and(|text| {
            text.starts_with("aborting due to") || text.starts_with("could not compile `")
        })
}

fn rule_for_code(code: &str) -> String {
    match code {
        "unknown_lints" => RUSTC_UNKNOWN_LINTS.to_owned(),
        "clippy::unknown_lints" | "clippy::unknown_clippy_lints" => CLIPPY_UNKNOWN.to_owned(),
        _ => code
            .split_once("::")
            .map_or_else(|| prefixed_rule("RUSTC", code), |(tool, lint)| tool_rule(tool, lint)),
    }
}

fn tool_rule(tool: &str, lint: &str) -> String {
    match tool {
        "clippy" => prefixed_rule("CLIPPY", lint),
        "rustdoc" => prefixed_rule("RUSTDOC", lint),
        _ => RUSTC_UNKNOWN.to_owned(),
    }
}

fn prefixed_rule(prefix: &str, name: &str) -> String {
    let body: String = name
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch.to_ascii_uppercase() } else { '_' })
        .collect();
    if body.chars().all(|ch| ch == '_') {
        RUSTC_UNKNOWN.to_owned()
    } else {
        format!("{prefix}_{body}")
    }
}

fn reporting_span(message: &Value) -> Option<&Value> {
    let primary = primary_span(message)?;
    (0..MAX_EXPANSION_DEPTH)
        .scan(Some(primary), |next, _depth| {
            let span = (*next)?;
            *next = span.pointer("/expansion/span");
            Some(span)
        })
        .find(|span| is_workspace_relative(span))
        .or(Some(primary))
}

fn is_workspace_relative(span: &Value) -> bool {
    span.get("file_name").and_then(Value::as_str).is_some_and(|name| {
        !name.starts_with('/') && !name.starts_with('<') && !name.contains(":\\")
    })
}

fn primary_span(message: &Value) -> Option<&Value> {
    message.get("spans")?.as_array()?.iter().find(|span| is_primary_span(span))
}

fn is_primary_span(span: &Value) -> bool {
    span.get("is_primary") == Some(&Value::Bool(true))
}

fn default_location() -> (String, u32) {
    (TOOL.to_owned(), 0)
}

fn span_location(span: &Value) -> (String, u32) {
    (span_file_name(span), span_line(span))
}

fn span_file_name(span: &Value) -> String {
    span.get("file_name").and_then(Value::as_str).map_or(TOOL, |value| value).to_owned()
}

fn full_span(span: &Value) -> Option<FindingSpan> {
    Some(FindingSpan {
        line_start: span_u32(span, "line_start")?,
        col_start: span_u32(span, "column_start")?.checked_sub(1)?,
        line_end: span_u32(span, "line_end")?,
        col_end: span_u32(span, "column_end")?.checked_sub(1)?,
    })
}

fn span_u32(span: &Value, key: &str) -> Option<u32> {
    let raw = span.get(key).and_then(Value::as_u64)?;
    let Ok(value) = u32::try_from(raw) else {
        return None;
    };
    Some(value)
}

fn span_line(span: &Value) -> u32 {
    span_u32(span, "line_start").map_or(0, |line| line)
}

fn message_text(message: &Value, code: Option<&str>) -> String {
    let base = message_text_raw(message);
    match code {
        Some(code) if !base.contains(code) => format!("{base}\n[diagnostic code: {code}]"),
        _ => base.to_owned(),
    }
}

fn message_text_raw(message: &Value) -> &str {
    message
        .get("rendered")
        .and_then(Value::as_str)
        .or_else(|| message.get("message").and_then(Value::as_str))
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map_or(TOOL, |text| text)
}
