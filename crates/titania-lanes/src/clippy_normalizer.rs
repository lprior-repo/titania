use serde_json::Value;
use titania_core::LaneFailure;

use crate::{Finding, FindingSpan, LaneReport, RuleId};

const TOOL: &str = "cargo clippy";
const CLIPPY_UNKNOWN: &str = "CLIPPY_UNKNOWN";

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
    input.lines().fold(NormalizerState::default(), NormalizerState::feed).finish()
}

#[derive(Debug, Default)]
struct NormalizerState {
    report: LaneReport,
    malformed_lines: usize,
}

impl NormalizerState {
    fn feed(self, line: &str) -> Self {
        match line.trim() {
            "" => self,
            trimmed => self.feed_json(trimmed),
        }
    }

    fn feed_json(mut self, line: &str) -> Self {
        match serde_json::from_str::<Value>(line) {
            Ok(value) => self.record_value(&value),
            Err(_) => self.malformed_lines = self.malformed_lines.saturating_add(1),
        }
        self
    }

    fn record_value(&mut self, value: &Value) {
        self.report.extend_finding(
            ClippyDiagnostic::from_value(value).map(ClippyDiagnostic::into_finding),
        );
    }

    fn finish(self) -> ClippyNormalization {
        suspicious_candidate(self.malformed_lines, self.report.finding_count()).map_or_else(
            || ClippyNormalization::Findings(self.report),
            ClippyNormalization::SuspiciousFailure,
        )
    }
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
        let lint_name = lint_code(message)?;
        let rule = rule_for_lint(lint_name, message)?;
        let (path, line_no) = message_location(message);
        let span = primary_span(message).and_then(full_span);
        Some(Self { rule, path, line: line_no, span, message: message_text(message, lint_name) })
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
    matches!(diagnostic_level(message), Some("warning" | "error"))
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

fn rule_for_lint(raw: &str, message: &Value) -> Option<RuleId> {
    if is_unknown_lint_message(message) {
        return unknown_rule();
    }
    typed_rule(raw).or_else(unknown_rule)
}

fn unknown_rule() -> Option<RuleId> {
    let Ok(rule) = RuleId::new(CLIPPY_UNKNOWN) else {
        return None;
    };
    Some(rule)
}

fn is_unknown_lint_message(message: &Value) -> bool {
    message
        .get("message")
        .and_then(Value::as_str)
        .is_some_and(|text| text.starts_with("unknown lint"))
}

fn normalized_lint_name(raw: &str) -> String {
    raw.chars().map(|ch| if ch == '-' { '_' } else { ch }).collect::<String>().to_ascii_uppercase()
}

fn typed_rule(code: &str) -> Option<RuleId> {
    let id = code.strip_prefix("clippy::").map_or_else(
        || format!("RUSTC_{}", normalized_lint_name(code)),
        |lint| format!("CLIPPY_{}", normalized_lint_name(lint)),
    );
    RuleId::new(&id).ok()
}

fn message_location(message: &Value) -> (String, u32) {
    primary_span(message).map_or_else(default_location, span_location)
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
        col_start: span_u32(span, "column_start")?,
        line_end: span_u32(span, "line_end")?,
        col_end: span_u32(span, "column_end")?,
    })
}

fn span_u32(span: &Value, key: &str) -> Option<u32> {
    span.get(key).and_then(Value::as_u64).and_then(|raw| u32::try_from(raw).ok())
}

fn span_line(span: &Value) -> u32 {
    let Some(raw) = span.get("line_start").and_then(Value::as_u64) else {
        return 0;
    };
    fit_line(raw)
}

fn fit_line(raw: u64) -> u32 {
    let Ok(line) = u32::try_from(raw) else {
        return 0;
    };
    line
}

fn message_text(message: &Value, lint: &str) -> String {
    let base = message_text_raw(message);
    if base.contains(lint) { base.to_owned() } else { format!("{base}\n[clippy lint: {lint}]") }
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

fn suspicious_candidate(malformed_lines: usize, findings: usize) -> Option<LaneFailure> {
    (malformed_lines > 0).then(|| suspicious_failure(malformed_lines, findings))
}

fn suspicious_failure(malformed_lines: usize, findings: usize) -> LaneFailure {
    LaneFailure::Suspicious {
        tool: TOOL.to_owned(),
        evidence: format!(
            "malformed clippy JSON lines: {malformed_lines} ({findings} parsed findings withheld)"
        ),
    }
}
