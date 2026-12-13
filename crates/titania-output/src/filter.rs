use serde_json::{Map, Value};
use thiserror::Error;

use crate::report_shape::{ReportShapeError, check_report_shape};

#[derive(Debug, Error)]
pub enum ReportFilterError {
    #[error("failed to parse report JSON for filtering: {0}")]
    ParseReport(#[from] serde_json::Error),
    #[error(transparent)]
    InvalidReport(#[from] ReportShapeError),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReportFilter {
    pub rule: Option<String>,
    pub lane: Option<String>,
    pub file_prefix: Option<String>,
    pub effect: Option<String>,
}

pub fn filter_report_json(
    report_json: &str,
    filter: &ReportFilter,
) -> Result<Value, ReportFilterError> {
    let parsed: Value = serde_json::from_str(report_json)?;
    check_report_shape(&parsed)?;
    Ok(filter_report_value(&parsed, filter))
}

#[must_use]
pub fn filter_report_value(report: &Value, filter: &ReportFilter) -> Value {
    let Some(obj) = report.as_object() else {
        return report.clone();
    };
    let mut cloned: Map<String, Value> = obj.clone();
    if let Some(findings) = cloned.get("code_findings").and_then(Value::as_array) {
        let kept: Vec<Value> =
            findings.iter().filter(|item| finding_matches(item, filter)).cloned().collect();
        drop(cloned.insert(String::from("code_findings"), Value::Array(kept)));
    }
    if let Some(lanes) = cloned.get("per_lane").and_then(Value::as_array) {
        let updated: Vec<Value> =
            lanes.iter().map(|entry| filter_lane_entry(entry, filter)).collect();
        drop(cloned.insert(String::from("per_lane"), Value::Array(updated)));
    }
    Value::Object(cloned)
}

fn filter_lane_entry(entry: &Value, filter: &ReportFilter) -> Value {
    let Some(obj) = entry.as_object() else {
        return entry.clone();
    };
    let Some(outcome) = obj.get("outcome").and_then(Value::as_object) else {
        return entry.clone();
    };
    let Some(findings) = outcome.get("Findings").and_then(Value::as_array) else {
        return entry.clone();
    };
    let kept: Vec<Value> =
        findings.iter().filter(|item| finding_matches(item, filter)).cloned().collect();
    let mut new_outcome = outcome.clone();
    drop(new_outcome.insert(String::from("Findings"), Value::Array(kept)));
    let mut new_entry = obj.clone();
    drop(new_entry.insert(String::from("outcome"), Value::Object(new_outcome)));
    Value::Object(new_entry)
}

#[must_use]
pub fn finding_matches(finding: &Value, filter: &ReportFilter) -> bool {
    let rule_ok = filter.rule.as_deref().is_none_or(|prefix| {
        finding
            .get("rule_id")
            .and_then(Value::as_str)
            .is_some_and(|id| id.to_ascii_uppercase().starts_with(&prefix.to_ascii_uppercase()))
    });
    let lane_ok = filter.lane.as_deref().is_none_or(|want| {
        finding
            .get("lane")
            .and_then(Value::as_str)
            .is_some_and(|lane| lane.eq_ignore_ascii_case(want))
    });
    let effect_ok = filter.effect.as_deref().is_none_or(|want| {
        finding
            .get("effect")
            .and_then(Value::as_str)
            .is_some_and(|eff| eff.eq_ignore_ascii_case(want))
    });
    let file_ok = filter.file_prefix.as_deref().is_none_or(|prefix| {
        extract_finding_file(finding.get("location")).is_some_and(|path| path.starts_with(prefix))
    });
    rule_ok && lane_ok && effect_ok && file_ok
}

fn extract_finding_file(location: Option<&Value>) -> Option<&str> {
    let loc = location?;
    if let Some(span) = loc.get("Span") {
        return span.get("file").or_else(|| span.get("path")).and_then(Value::as_str);
    }
    if let Some(manifest) = loc.get("Manifest") {
        return manifest.get("file").or_else(|| manifest.get("path")).and_then(Value::as_str);
    }
    None
}
