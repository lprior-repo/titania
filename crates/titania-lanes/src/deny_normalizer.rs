use serde_json::Value;
use titania_core::LaneFailure;

use crate::{Finding, LaneReport, RuleId};

const TOOL: &str = "cargo-deny";
const RULE_ADVISORY: &str = "DENY_ADVISORY";
const RULE_LICENSE: &str = "DENY_LICENSE";
const RULE_BANNED: &str = "DENY_BANNED_CRATE";
const RULE_MULTIPLE: &str = "DENY_MULTIPLE_VERSIONS";
const RULE_UNKNOWN_REGISTRY: &str = "DENY_UNKNOWN_REGISTRY";
const RULE_UNKNOWN_GIT: &str = "DENY_UNKNOWN_GIT";
const RULE_UNKNOWN: &str = "DENY_UNKNOWN";
const RULE_INFRA: &str = "DENY_INFRA_FAILURE";

#[derive(Debug, Clone)]
pub enum DenyNormalization {
    Findings(LaneReport),
    SuspiciousFailure(LaneFailure),
    InfraFailure { failure: LaneFailure, report: LaneReport },
}

impl DenyNormalization {
    #[must_use]
    pub fn is_clean(&self) -> bool {
        matches!(self, Self::Findings(report) if report.is_clean())
    }

    #[must_use]
    pub fn findings(&self) -> &[Finding] {
        match self {
            Self::Findings(report) | Self::InfraFailure { report, .. } => report.findings(),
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
            Self::Findings(report) | Self::InfraFailure { report, .. } => report.render(),
            Self::SuspiciousFailure(failure) => format!("{TOOL}: {failure:?}\n"),
        }
    }

    #[must_use]
    pub const fn failure(&self) -> Option<&LaneFailure> {
        match self {
            Self::Findings(_) => None,
            Self::SuspiciousFailure(failure) | Self::InfraFailure { failure, .. } => Some(failure),
        }
    }
}

#[must_use]
pub fn normalize_deny_json(input: &str) -> DenyNormalization {
    input.lines().fold(NormalizerState::default(), NormalizerState::feed).finish()
}

#[must_use]
pub fn deny_missing_binary() -> DenyNormalization {
    DenyNormalization::InfraFailure {
        failure: LaneFailure::Infra {
            tool: TOOL.to_owned(),
            reason: String::from("cargo-deny binary is unavailable"),
        },
        report: single_finding_report(RULE_INFRA, TOOL, 0, "cargo-deny binary is unavailable"),
    }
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
        self.report
            .extend_finding(DenyDiagnostic::from_value(value).map(DenyDiagnostic::into_finding));
    }

    fn finish(self) -> DenyNormalization {
        suspicious_candidate(self.report.is_clean(), self.malformed_lines).map_or_else(
            || DenyNormalization::Findings(self.report),
            DenyNormalization::SuspiciousFailure,
        )
    }
}

#[derive(Debug)]
struct DenyDiagnostic {
    rule: RuleId,
    path: String,
    line: u32,
    message: String,
}

impl DenyDiagnostic {
    fn from_value(value: &Value) -> Option<Self> {
        let fields = diagnostic_fields(value)?;
        reportable_severity(fields).then_some(())?;
        let message = diagnostic_message(fields);
        let rule = rule_for_diagnostic(fields, &message)?;
        let (path, line) = diagnostic_location(fields);
        Some(Self { rule, path, line, message })
    }

    fn into_finding(self) -> Finding {
        Finding::new(self.rule, self.path, self.line, self.message)
    }
}

fn diagnostic_fields(value: &Value) -> Option<&Value> {
    (value.get("type").and_then(Value::as_str) == Some("diagnostic"))
        .then_some(())
        .and_then(|()| value.get("fields"))
}

fn reportable_severity(fields: &Value) -> bool {
    matches!(fields.get("severity").and_then(Value::as_str), Some("warning" | "error"))
}

fn diagnostic_message(fields: &Value) -> String {
    fields
        .get("message")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|message| !message.is_empty())
        .map_or(TOOL, |message| message)
        .to_owned()
}

fn rule_for_diagnostic(fields: &Value, message: &str) -> Option<RuleId> {
    let code = fields.get("code").and_then(Value::as_str);
    let Ok(rule) = RuleId::new(rule_name(code, message)) else {
        return None;
    };
    Some(rule)
}

fn rule_name(code: Option<&str>, message: &str) -> &'static str {
    match code {
        Some("vulnerability" | "notice" | "unmaintained" | "unsound" | "yanked") => RULE_ADVISORY,
        Some("rejected" | "unlicensed") => RULE_LICENSE,
        Some("banned") => RULE_BANNED,
        Some("duplicate") => RULE_MULTIPLE,
        Some("source-not-allowed") => source_rule(message),
        Some(value) if value.to_ascii_lowercase().starts_with("rustsec-") => RULE_ADVISORY,
        _other => RULE_UNKNOWN,
    }
}

fn source_rule(message: &str) -> &'static str {
    (message.contains("unknown git") || message.contains("git source"))
        .then_some(RULE_UNKNOWN_GIT)
        .map_or(RULE_UNKNOWN_REGISTRY, |rule| rule)
}

fn diagnostic_location(fields: &Value) -> (String, u32) {
    primary_label(fields).map_or_else(default_location, label_location)
}

fn primary_label(fields: &Value) -> Option<&Value> {
    fields.get("labels")?.as_array()?.first()
}

fn default_location() -> (String, u32) {
    (TOOL.to_owned(), 0)
}

fn label_location(label: &Value) -> (String, u32) {
    (label_span(label), label_line(label))
}

fn label_span(label: &Value) -> String {
    label.get("span").and_then(Value::as_str).map_or(TOOL, |value| value).to_owned()
}

fn label_line(label: &Value) -> u32 {
    let Some(raw) = label.get("line").and_then(Value::as_u64) else {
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

fn suspicious_candidate(is_clean: bool, malformed_lines: usize) -> Option<LaneFailure> {
    (is_clean && malformed_lines > 0).then(|| LaneFailure::Suspicious {
        tool: TOOL.to_owned(),
        evidence: format!("malformed cargo-deny JSON lines: {malformed_lines}"),
    })
}

fn single_finding_report(rule: &str, path: &str, line: u32, message: &str) -> LaneReport {
    let mut report = LaneReport::new();
    let Ok(rule_id) = RuleId::new(rule) else {
        return report;
    };
    report.push(Finding::new(rule_id, path, line, message.to_owned()));
    report
}
