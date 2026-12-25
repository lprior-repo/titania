use serde_json::Value;
use titania_core::LaneFailure;

use crate::{DependencyRef, Finding, LaneReport, RuleId};

const TOOL: &str = "cargo-deny";
const RULE_ADVISORY: &str = "DENY_ADVISORY";
const RULE_LICENSE: &str = "DENY_LICENSE";
const RULE_BANNED: &str = "DENY_BANNED_CRATE";
const RULE_MULTIPLE: &str = "DENY_MULTIPLE_VERSIONS";
const RULE_UNKNOWN_REGISTRY: &str = "DENY_UNKNOWN_REGISTRY";
const RULE_UNKNOWN_GIT: &str = "DENY_UNKNOWN_GIT";
const RULE_UNKNOWN: &str = "DENY_UNKNOWN";
const RULE_WILDCARD: &str = "DENY_WILDCARD_DEPENDENCY";
const RULE_MALFORMED: &str = "DENY_MALFORMED_OUTPUT";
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

    #[must_use]
    pub fn gate_report(&self) -> LaneReport {
        let mut report = self.report().clone();
        report.extend_finding(self.malformed_finding());
        report
    }

    fn malformed_finding(&self) -> Option<Finding> {
        match self {
            Self::SuspiciousFailure(failure, _) => finding_for_malformed(failure),
            Self::Findings(_) | Self::InfraFailure(..) => None,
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

fn finding_for_malformed(failure: &LaneFailure) -> Option<Finding> {
    let LaneFailure::Suspicious { evidence, .. } = failure else {
        return None;
    };
    let Ok(rule) = RuleId::new(RULE_MALFORMED) else {
        return None;
    };
    Some(Finding::new(rule, TOOL, 0, evidence.clone()))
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
            Ok(value) if is_known_record(&value) => self.record_value(&value),
            Ok(_) | Err(_) => self.record_unparsed(line),
        }
        self
    }

    fn record_unparsed(&mut self, line: &str) {
        let counted = usize::from(line.starts_with('{'));
        self.malformed_lines = self.malformed_lines.saturating_add(counted);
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
    dependency: Option<DependencyRef>,
    informational: bool,
}

impl DenyDiagnostic {
    fn from_value(value: &Value) -> Option<Self> {
        let fields = diagnostic_fields(value)?;
        reportable_severity(fields).then_some(())?;
        let message = diagnostic_message(fields);
        let rule = rule_for_diagnostic(fields)?;
        let dependency = diagnostic_dependency(fields);
        let informational = is_warning(fields);
        Some(Self { rule, message, dependency, informational })
    }

    fn into_finding(self) -> Finding {
        let finding =
            Finding::new(self.rule, TOOL, 0, self.message).with_informational(self.informational);
        match self.dependency {
            Some(dependency) => finding.with_dependency(dependency),
            None => finding,
        }
    }
}

fn diagnostic_fields(value: &Value) -> Option<&Value> {
    (value.get("type").and_then(Value::as_str) == Some("diagnostic"))
        .then_some(())
        .and_then(|()| value.get("fields"))
}

fn is_known_record(value: &Value) -> bool {
    match value.get("type").and_then(Value::as_str) {
        Some("diagnostic") => value.get("fields").is_some_and(Value::is_object),
        Some("summary" | "log") => true,
        _other => false,
    }
}

fn reportable_severity(fields: &Value) -> bool {
    !matches!(fields.get("severity").and_then(Value::as_str), Some("note" | "help"))
}

fn is_warning(fields: &Value) -> bool {
    fields.get("severity").and_then(Value::as_str) == Some("warning")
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

fn rule_for_diagnostic(fields: &Value) -> Option<RuleId> {
    let code = fields.get("code").and_then(Value::as_str);
    let Ok(rule) = RuleId::new(rule_name(code, fields)) else {
        return None;
    };
    Some(rule)
}

fn rule_name(code: Option<&str>, fields: &Value) -> &'static str {
    match code {
        Some("vulnerability" | "notice" | "unmaintained" | "unsound" | "yanked") => RULE_ADVISORY,
        Some("rejected" | "unlicensed" | "no-license-field" | "empty-license-field") => {
            RULE_LICENSE
        }
        Some("banned" | "not-allowed") => RULE_BANNED,
        Some("duplicate") => RULE_MULTIPLE,
        Some("wildcard") => RULE_WILDCARD,
        Some("git-source-underspecified") => RULE_UNKNOWN_GIT,
        Some("source-not-allowed") => source_rule(fields),
        Some(value) if value.to_ascii_lowercase().starts_with("rustsec-") => RULE_ADVISORY,
        _other => RULE_UNKNOWN,
    }
}

fn source_rule(fields: &Value) -> &'static str {
    label_spans(fields)
        .any(|span| span.contains("git+"))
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

const CRATE_SCOPED_SPAN_CODES: &[&str] = &[
    "vulnerability",
    "notice",
    "unmaintained",
    "unsound",
    "yanked",
    "banned",
    "not-allowed",
    "duplicate",
    "wildcard",
    "source-not-allowed",
    "git-source-underspecified",
];

fn diagnostic_dependency(fields: &Value) -> Option<DependencyRef> {
    graph_dependency(fields).or_else(|| span_scoped_dependency(fields))
}

fn graph_dependency(fields: &Value) -> Option<DependencyRef> {
    let krate = fields.get("graphs")?.as_array()?.first()?.get("Krate")?;
    let name = krate.get("name")?.as_str()?;
    let version = krate.get("version")?.as_str()?;
    Some(DependencyRef::new(name.to_owned(), version.to_owned()))
}

fn span_scoped_dependency(fields: &Value) -> Option<DependencyRef> {
    let code = fields.get("code").and_then(Value::as_str)?;
    CRATE_SCOPED_SPAN_CODES
        .contains(&code)
        .then(|| label_spans(fields).find_map(span_dependency))
        .flatten()
}

fn span_dependency(span: &str) -> Option<DependencyRef> {
    let mut tokens = span.split_whitespace();
    let name = tokens.next()?;
    let version = tokens.next()?.trim_end_matches(',');
    version
        .chars()
        .next()
        .filter(char::is_ascii_digit)
        .map(|_| DependencyRef::new(name.to_owned(), version.to_owned()))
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
