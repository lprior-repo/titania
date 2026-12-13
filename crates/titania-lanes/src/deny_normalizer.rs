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
    SuspiciousFailure(LaneFailure, LaneReport),
    InfraFailure(LaneFailure, LaneReport),
}

impl DenyNormalization {
    #[must_use]
    pub fn is_clean(&self) -> bool {
        matches!(self, Self::Findings(report) if report.is_clean())
    }

    #[must_use]
    pub fn findings(&self) -> &[Finding] {
        self.report().findings()
    }

    #[must_use]
    pub fn finding_count(&self) -> usize {
        self.findings().len()
    }

    #[must_use]
    pub fn render(&self) -> String {
        match self {
            Self::SuspiciousFailure(failure, report) => suspicious_render(failure, report),
            Self::Findings(report) | Self::InfraFailure(_, report) => report.render(),
        }
    }

    #[must_use]
    pub const fn failure(&self) -> Option<&LaneFailure> {
        match self {
            Self::Findings(_) => None,
            Self::SuspiciousFailure(failure, _) | Self::InfraFailure(failure, _) => Some(failure),
        }
    }

    const fn report(&self) -> &LaneReport {
        match self {
            Self::Findings(report)
            | Self::SuspiciousFailure(_, report)
            | Self::InfraFailure(_, report) => report,
        }
    }
}

fn suspicious_render(failure: &LaneFailure, report: &LaneReport) -> String {
    format!("{TOOL}: {failure:?}\n{}", report.render())
}

#[must_use]
pub fn normalize_deny_json(input: &str) -> DenyNormalization {
    input.lines().fold(NormalizerState::default(), NormalizerState::feed).finish()
}

#[must_use]
pub fn deny_missing_binary() -> DenyNormalization {
    DenyNormalization::InfraFailure(
        LaneFailure::Infra {
            tool: TOOL.to_owned(),
            reason: String::from("cargo-deny binary is unavailable"),
        },
        single_finding_report(RULE_INFRA, TOOL, 0, "cargo-deny binary is unavailable"),
    )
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
        let Self { report, malformed_lines } = self;
        match suspicious_candidate(malformed_lines) {
            Some(failure) => DenyNormalization::SuspiciousFailure(failure, report),
            None => DenyNormalization::Findings(report),
        }
    }
}

#[derive(Debug)]
struct DenyDiagnostic {
    rule: RuleId,
    message: String,
    dependency: Option<(String, String)>,
}

impl DenyDiagnostic {
    fn from_value(value: &Value) -> Option<Self> {
        let fields = diagnostic_fields(value)?;
        reportable_severity(fields).then_some(())?;
        let message = diagnostic_message(fields);
        let rule = rule_for_diagnostic(fields, &message)?;
        let dependency = diagnostic_dependency(fields);
        Some(Self { rule, message, dependency })
    }

    fn into_finding(self) -> Finding {
        let finding = Finding::new(self.rule, TOOL, 0, self.message);
        match self.dependency {
            Some((name, version)) => finding.with_dependency(name, version),
            None => finding,
        }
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
    RuleId::new(rule_name(code, fields, message)).ok()
}

fn rule_name(code: Option<&str>, fields: &Value, message: &str) -> &'static str {
    match code {
        Some("vulnerability" | "notice" | "unmaintained" | "unsound" | "yanked") => RULE_ADVISORY,
        Some("rejected" | "unlicensed" | "no-license-field" | "empty-license-field") => {
            RULE_LICENSE
        }
        Some("banned" | "not-allowed") => RULE_BANNED,
        Some("duplicate") => RULE_MULTIPLE,
        Some("git-source-underspecified") => RULE_UNKNOWN_GIT,
        Some("source-not-allowed") => source_rule(fields, message),
        _other => RULE_UNKNOWN,
    }
}

fn source_rule(fields: &Value, message: &str) -> &'static str {
    let git_span = label_spans(fields).any(|span| span.starts_with("git+"));
    (git_span || message.contains("'git'") || message.contains("git source"))
        .then_some(RULE_UNKNOWN_GIT)
        .map_or(RULE_UNKNOWN_REGISTRY, |rule| rule)
}

fn label_spans(fields: &Value) -> impl Iterator<Item = &str> {
    fields
        .get("labels")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|label| label.get("span").and_then(Value::as_str))
}

fn diagnostic_dependency(fields: &Value) -> Option<(String, String)> {
    graph_dependency(fields).or_else(|| label_spans(fields).find_map(span_dependency))
}

fn graph_dependency(fields: &Value) -> Option<(String, String)> {
    let krate = fields.get("graphs")?.as_array()?.first()?.get("Krate")?;
    let name = krate.get("name")?.as_str()?;
    let version = krate.get("version")?.as_str()?;
    Some((name.to_owned(), version.to_owned()))
}

fn span_dependency(span: &str) -> Option<(String, String)> {
    let mut tokens = span.split_whitespace();
    let name = tokens.next()?;
    let version = tokens.next()?.trim_end_matches(',');
    version
        .chars()
        .next()
        .filter(char::is_ascii_digit)
        .map(|_| (name.to_owned(), version.to_owned()))
}

fn suspicious_candidate(malformed_lines: usize) -> Option<LaneFailure> {
    (malformed_lines > 0).then(|| LaneFailure::Suspicious {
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
