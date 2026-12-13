use std::collections::BTreeMap;

use serde_json::{Map, Value};
use thiserror::Error;
use titania_core::Digest;

use crate::report_shape::{ReportShapeError, check_report_shape};

#[derive(Debug, Error)]
pub enum ReportMergeError {
    #[error("failed to parse report JSON for merge: {0}")]
    ParseReport(#[from] serde_json::Error),
    #[error("merge requires at least one report")]
    EmptyInput,
    #[error("merge input at index {index}: {source}")]
    InvalidReport { index: usize, source: ReportShapeError },
}

pub fn merge_report_jsons(inputs: &[String]) -> Result<Value, ReportMergeError> {
    if inputs.is_empty() {
        return Err(ReportMergeError::EmptyInput);
    }
    let parsed: Vec<Value> =
        inputs.iter().map(|raw| serde_json::from_str(raw)).collect::<Result<Vec<_>, _>>()?;
    parsed.iter().enumerate().try_for_each(|(index, value)| {
        check_report_shape(value)
            .map_err(|source| ReportMergeError::InvalidReport { index, source })
    })?;
    merge_report_values(&parsed)
}

pub fn merge_report_values(reports: &[Value]) -> Result<Value, ReportMergeError> {
    if reports.is_empty() {
        return Err(ReportMergeError::EmptyInput);
    }
    let mut state = MergeAccumulator::new(reports.len());
    for report in reports {
        absorb_report(&mut state, report);
    }
    Ok(state.finish())
}

struct MergeAccumulator {
    merged_count: usize,
    highest_rank: u8,
    variant: &'static str,
    scope: String,
    findings: BTreeMap<String, Value>,
    failures: BTreeMap<String, Value>,
    diagnostics: BTreeMap<String, Value>,
    per_lane: Vec<Value>,
}

impl MergeAccumulator {
    fn new(merged_count: usize) -> Self {
        Self {
            merged_count,
            highest_rank: 0,
            variant: "Pass",
            scope: String::from("Edit"),
            findings: BTreeMap::new(),
            failures: BTreeMap::new(),
            diagnostics: BTreeMap::new(),
            per_lane: Vec::new(),
        }
    }

    fn finish(self) -> Value {
        let mut obj = Map::new();
        drop(obj.insert(String::from("variant"), Value::String(self.variant.to_owned())));
        drop(obj.insert(String::from("scope"), Value::String(self.scope)));
        drop(obj.insert(
            String::from("merged_report_count"),
            Value::Number(serde_json::Number::from(self.merged_count)),
        ));
        drop(obj.insert(
            String::from("code_findings"),
            Value::Array(self.findings.into_values().collect()),
        ));
        drop(obj.insert(
            String::from("gate_failures"),
            Value::Array(self.failures.into_values().collect()),
        ));
        drop(obj.insert(
            String::from("diagnostics"),
            Value::Array(self.diagnostics.into_values().collect()),
        ));
        drop(obj.insert(String::from("per_lane"), Value::Array(self.per_lane)));
        Value::Object(obj)
    }
}

fn variant_precedence(variant: &str) -> (u8, &'static str) {
    match variant {
        "InputError" => (4, "InputError"),
        "PolicyError" => (3, "PolicyError"),
        "Reject" => (2, "Reject"),
        _ => (1, "Pass"),
    }
}

fn absorb_findings(target: &mut BTreeMap<String, Value>, report: &Value) {
    let Some(items) = report.get("code_findings").and_then(Value::as_array) else {
        return;
    };
    for finding in items {
        absorb_one_finding(target, finding);
    }
}

fn absorb_one_finding(target: &mut BTreeMap<String, Value>, finding: &Value) {
    let key = finding_fingerprint(finding);
    let _ = target.entry(key).or_insert_with(|| finding.clone());
}

fn absorb_keyed(target: &mut BTreeMap<String, Value>, report: &Value, field: &str) {
    let Some(items) = report.get(field).and_then(Value::as_array) else {
        return;
    };
    for item in items {
        absorb_one_keyed(target, item);
    }
}

fn absorb_one_keyed(target: &mut BTreeMap<String, Value>, item: &Value) {
    let key = Digest::from_bytes(item.to_string().as_bytes()).as_hex().to_owned();
    let _ = target.entry(key).or_insert_with(|| item.clone());
}

fn finding_fingerprint(finding: &Value) -> String {
    let rule = finding.get("rule_id").and_then(Value::as_str).map_or("", |v| v);
    let effect = finding.get("effect").and_then(Value::as_str).map_or("", |v| v);
    let msg = finding.get("message").and_then(Value::as_str).map_or("", |v| v);
    let loc = finding.get("location").map_or_else(String::new, Value::to_string);
    let raw = format!("{rule}\0{effect}\0{loc}\0{msg}");
    Digest::from_bytes(raw.as_bytes()).as_hex().to_owned()
}

fn absorb_report(state: &mut MergeAccumulator, report: &Value) {
    let variant = report.get("variant").and_then(Value::as_str).map_or("Pass", |v| v);
    let (rank, canonical) = variant_precedence(variant);
    if rank > state.highest_rank {
        state.highest_rank = rank;
        state.variant = canonical;
    }
    if let Some(scope) = report.get("scope").and_then(Value::as_str) {
        scope.clone_into(&mut state.scope);
    }
    absorb_findings(&mut state.findings, report);
    absorb_keyed(&mut state.failures, report, "gate_failures");
    absorb_keyed(&mut state.diagnostics, report, "diagnostics");
    if let Some(lanes) = report.get("per_lane").and_then(Value::as_array) {
        state.per_lane.extend(lanes.iter().cloned());
    }
}
