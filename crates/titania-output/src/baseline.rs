use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use thiserror::Error;
use titania_core::{Digest, ReportKind};

use crate::{
    place::{place_of, subject_of},
    report_items::{is_rejecting, list},
    report_shape::{ReportInputError, check_report_shape, parse_report_json, report_kind_of},
    verify_receipt::is_valid_blake3_hex,
};

pub const BASELINE_SCHEMA_VERSION: &str = "titania-baseline-v1";

#[derive(Debug, Error)]
pub enum BaselineError {
    #[error(transparent)]
    InvalidReport(ReportInputError),
    #[error("failed to parse baseline JSON: {0}")]
    ParseBaseline(serde_json::Error),
    #[error("unsupported baseline schema `{0}`; expected `{BASELINE_SCHEMA_VERSION}`")]
    UnsupportedSchema(String),
    #[error("baseline integrity digest mismatch: expected `{expected}`, found `{actual}`")]
    DigestMismatch { expected: String, actual: String },
    #[error("malformed baseline: {0}")]
    Malformed(&'static str),
    #[error("failed to serialize baseline JSON: {0}")]
    Serialize(serde_json::Error),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BaselineEntry {
    pub fingerprint: String,
    pub rule_id: String,
    pub lane: String,
    pub file: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BaselineFile {
    pub schema: String,
    pub digest: String,
    pub total: usize,
    pub entries: Vec<BaselineEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BaselineCheckSummary {
    pub new_count: usize,
    pub baselined_count: usize,
    pub stale_count: usize,
    pub stale_fingerprints: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct BaselineCheckResult {
    pub summary: BaselineCheckSummary,
    pub filtered_report: Value,
}

impl BaselineCheckResult {
    #[must_use]
    pub fn fail_on_new_outcome(&self) -> ReportKind {
        let variant = report_kind_of(&self.filtered_report).map_or(ReportKind::InputError, |v| v);
        match variant {
            ReportKind::Pass if self.summary.new_count > 0 => ReportKind::Reject,
            other => other,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BaselineRatchetResult {
    pub baseline: BaselineFile,
    pub kept_count: usize,
    pub removed_count: usize,
}

#[must_use]
pub fn finding_fingerprint(finding: &Value) -> String {
    let lane = finding.get("lane").and_then(Value::as_str).map_or("unknown", |v| v);
    let rule = finding.get("rule_id").and_then(Value::as_str).map_or("TITANIA_UNKNOWN_RULE", |v| v);
    let msg = finding.get("message").and_then(Value::as_str).map_or("", |v| v);
    let (file, row_num) = extract_file_and_line(finding.get("location"));
    let payload = format!("titania-finding-v1\0{lane}\0{rule}\0{file}\0{row_num}\0{msg}");
    Digest::from_bytes(payload.as_bytes()).as_hex().to_owned()
}

#[must_use]
pub fn compute_baseline_digest(entries: &[BaselineEntry]) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(entries.len().saturating_add(1));
    parts.push(format!("{BASELINE_SCHEMA_VERSION}\n"));
    for entry in entries {
        parts.push(format!(
            "{}|{}|{}|{}\n",
            entry.fingerprint, entry.rule_id, entry.lane, entry.file
        ));
    }
    let joined = parts.concat();
    Digest::from_bytes(joined.as_bytes()).as_hex().to_owned()
}

pub fn create_baseline_from_report_json(report_json: &str) -> Result<BaselineFile, BaselineError> {
    let value = parse_report_value(report_json)?;
    Ok(create_baseline_from_value(&value))
}

#[must_use]
pub fn create_baseline_from_value(report: &Value) -> BaselineFile {
    let mut by_fp: BTreeMap<String, BaselineEntry> = BTreeMap::new();
    if let Some(findings) = report.get("code_findings").and_then(Value::as_array) {
        insert_finding_entries(findings, &mut by_fp);
    }
    build_baseline_file(by_fp.into_values().collect())
}

fn insert_finding_entries(findings: &[Value], by_fp: &mut BTreeMap<String, BaselineEntry>) {
    for finding in findings {
        let key = finding_fingerprint(finding);
        let _ = by_fp.entry(key).or_insert_with(|| entry_from_finding(finding));
    }
}

fn entry_from_finding(finding: &Value) -> BaselineEntry {
    let fingerprint = finding_fingerprint(finding);
    let rule_id = finding
        .get("rule_id")
        .and_then(Value::as_str)
        .map_or("TITANIA_UNKNOWN_RULE", |v| v)
        .to_owned();
    let lane = finding.get("lane").and_then(Value::as_str).map_or("unknown", |v| v).to_owned();
    let (file, _) = extract_file_and_line(finding.get("location"));
    BaselineEntry { fingerprint, rule_id, lane, file }
}

fn build_baseline_file(mut entries: Vec<BaselineEntry>) -> BaselineFile {
    entries.sort_by(|left, right| left.fingerprint.cmp(&right.fingerprint));
    let digest = compute_baseline_digest(&entries);
    let total = entries.len();
    BaselineFile { schema: String::from(BASELINE_SCHEMA_VERSION), digest, total, entries }
}

fn parse_report_value(report_json: &str) -> Result<Value, BaselineError> {
    parse_report_json(report_json).map_err(BaselineError::InvalidReport)
}

pub fn parse_and_verify_baseline(raw: &str) -> Result<BaselineFile, BaselineError> {
    let parsed: BaselineFile = serde_json::from_str(raw).map_err(BaselineError::ParseBaseline)?;
    if parsed.schema != BASELINE_SCHEMA_VERSION {
        return Err(BaselineError::UnsupportedSchema(parsed.schema));
    }
    let expected = compute_baseline_digest(&parsed.entries);
    if parsed.digest != expected {
        return Err(BaselineError::DigestMismatch { expected, actual: parsed.digest });
    }
    if parsed.total != parsed.entries.len() {
        return Err(BaselineError::Malformed("`total` differs from the number of entries"));
    }
    if !parsed.entries.is_sorted_by(|left, right| left.fingerprint < right.fingerprint) {
        return Err(BaselineError::Malformed("fingerprints are repeated or out of order"));
    }
    if !parsed.entries.iter().all(is_unambiguous) {
        return Err(BaselineError::Malformed("an entry field breaks the digest framing"));
    }
    Ok(parsed)
}

fn is_unambiguous(entry: &BaselineEntry) -> bool {
    is_valid_blake3_hex(&entry.fingerprint)
        && ![&entry.rule_id, &entry.lane].iter().any(|field| field.contains(['|', '\n']))
        && !entry.file.contains('\n')
}

pub fn render_baseline_json(baseline: &BaselineFile) -> Result<String, BaselineError> {
    serde_json::to_string_pretty(baseline).map_err(BaselineError::Serialize)
}

pub fn check_report_json_against_baseline(
    baseline_raw: &str,
    report_json: &str,
) -> Result<BaselineCheckResult, BaselineError> {
    let baseline = parse_and_verify_baseline(baseline_raw)?;
    let report = parse_report_value(report_json)?;
    Ok(check_value_against_baseline(&baseline, &report))
}

#[must_use]
pub fn check_value_against_baseline(
    baseline: &BaselineFile,
    report: &Value,
) -> BaselineCheckResult {
    let known: BTreeSet<&str> = baseline.entries.iter().map(|e| e.fingerprint.as_str()).collect();
    let mut seen_known: BTreeSet<String> = BTreeSet::new();
    let mut new_findings: Vec<Value> = Vec::new();
    let mut baselined_count: usize = 0;

    if let Some(findings) = report.get("code_findings").and_then(Value::as_array) {
        partition_findings(
            findings,
            &known,
            &mut seen_known,
            &mut new_findings,
            &mut baselined_count,
        );
    }

    let stale_fingerprints: Vec<String> = baseline
        .entries
        .iter()
        .filter(|entry| !seen_known.contains(&entry.fingerprint))
        .map(|entry| entry.fingerprint.clone())
        .collect();

    let summary = BaselineCheckSummary {
        new_count: new_findings.len(),
        baselined_count,
        stale_count: stale_fingerprints.len(),
        stale_fingerprints,
    };
    let filtered_report = build_filtered_report(report, &known, new_findings, &summary);
    BaselineCheckResult { summary, filtered_report }
}

fn partition_findings(
    findings: &[Value],
    known: &BTreeSet<&str>,
    seen_known: &mut BTreeSet<String>,
    new_findings: &mut Vec<Value>,
    baselined_count: &mut usize,
) {
    for finding in findings {
        classify_finding(finding, known, seen_known, new_findings, baselined_count);
    }
}

fn classify_finding(
    finding: &Value,
    known: &BTreeSet<&str>,
    seen_known: &mut BTreeSet<String>,
    new_findings: &mut Vec<Value>,
    baselined_count: &mut usize,
) {
    let fp = finding_fingerprint(finding);
    if known.contains(fp.as_str()) {
        let _ = seen_known.insert(fp);
        *baselined_count = baselined_count.saturating_add(1);
        return;
    }
    new_findings.push(finding.clone());
}

fn build_filtered_report(
    report: &Value,
    known: &BTreeSet<&str>,
    new_findings: Vec<Value>,
    summary: &BaselineCheckSummary,
) -> Value {
    let Some(obj) = report.as_object() else {
        return report.clone();
    };
    let mut cloned: Map<String, Value> = obj.clone();
    let lanes: Vec<Value> =
        list(report, "per_lane").iter().map(|entry| drop_known_findings(entry, known)).collect();
    let cleared = new_findings.is_empty()
        && list(report, "gate_failures").is_empty()
        && !lanes.iter().any(lane_still_fails)
        && check_report_shape(report).is_ok();
    drop(cloned.insert(String::from("code_findings"), Value::Array(new_findings)));
    if cleared && cloned.get("variant").and_then(Value::as_str) == Some("Reject") {
        drop(cloned.insert(String::from("variant"), Value::String(String::from("Pass"))));
        drop(cloned.remove("receipt"));
    }
    if let Some(slot @ Value::Array(_)) = cloned.get_mut("per_lane") {
        *slot = Value::Array(lanes);
    }
    if let Ok(summary_val) = serde_json::to_value(summary) {
        drop(cloned.insert(String::from("baseline_summary"), summary_val));
    }
    Value::Object(cloned)
}

fn drop_known_findings(entry: &Value, known: &BTreeSet<&str>) -> Value {
    let mut kept = entry.clone();
    if let Some(Value::Array(findings)) = kept.pointer_mut("/outcome/Findings") {
        findings.retain(|finding| !known.contains(finding_fingerprint(finding).as_str()));
    }
    kept
}

fn lane_still_fails(entry: &Value) -> bool {
    entry.pointer("/outcome/Failed").is_some()
        || entry
            .get("outcome")
            .is_some_and(|outcome| list(outcome, "Findings").iter().any(is_rejecting))
}

pub fn ratchet_baseline_from_json(
    baseline_raw: &str,
    report_json: &str,
) -> Result<BaselineRatchetResult, BaselineError> {
    let baseline = parse_and_verify_baseline(baseline_raw)?;
    let report = parse_report_value(report_json)?;
    Ok(ratchet_baseline_from_value(&baseline, &report))
}

#[must_use]
pub fn ratchet_baseline_from_value(
    baseline: &BaselineFile,
    report: &Value,
) -> BaselineRatchetResult {
    let active: BTreeSet<String> = collect_report_fingerprints(report);
    let kept: Vec<BaselineEntry> = baseline
        .entries
        .iter()
        .filter(|entry| active.contains(&entry.fingerprint))
        .cloned()
        .collect();
    let kept_count = kept.len();
    let removed_count = baseline.entries.len().saturating_sub(kept_count);
    let ratcheted = build_baseline_file(kept);
    BaselineRatchetResult { baseline: ratcheted, kept_count, removed_count }
}

fn collect_report_fingerprints(report: &Value) -> BTreeSet<String> {
    let Some(findings) = report.get("code_findings").and_then(Value::as_array) else {
        return BTreeSet::new();
    };
    findings.iter().map(finding_fingerprint).collect()
}

fn extract_file_and_line(location: Option<&Value>) -> (String, u64) {
    let place = place_of(location, &subject_of(location));
    (place.file, place.line)
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use titania_core::ReportKind;

    use super::{check_value_against_baseline, create_baseline_from_value};

    fn finding() -> serde_json::Value {
        json!({
            "lane": "AstGrep",
            "rule_id": "BYPASS_ALLOW_ATTR",
            "effect": "Reject",
            "location": { "Span": { "file": "src/a.rs", "line_start": 4 } },
            "message": "allow"
        })
    }

    fn outcome(report: &serde_json::Value, baselined: &serde_json::Value) -> ReportKind {
        let baseline = create_baseline_from_value(baselined);
        check_value_against_baseline(&baseline, report).fail_on_new_outcome()
    }

    #[test]
    fn fail_on_new_outcome_follows_the_filtered_variant() {
        let empty = json!({ "variant": "Reject", "code_findings": [], "gate_failures": [], "per_lane": [] });
        let known = json!({ "variant": "Reject", "code_findings": [finding()], "gate_failures": [], "per_lane": [] });
        let gated = json!({
            "variant": "Reject",
            "code_findings": [finding()],
            "gate_failures": [{ "InfraFailure": { "tool": "cargo", "reason": "boom" } }],
            "per_lane": []
        });
        let policy = json!({ "variant": "PolicyError", "diagnostics": [] });
        let input = json!({ "variant": "InputError", "diagnostics": [] });
        let outcomes = [
            outcome(&known, &known),
            outcome(&known, &empty),
            outcome(&gated, &known),
            outcome(&policy, &empty),
            outcome(&input, &empty),
        ];
        assert_eq!(
            outcomes,
            [
                ReportKind::Pass,
                ReportKind::Reject,
                ReportKind::Reject,
                ReportKind::PolicyError,
                ReportKind::InputError
            ]
        );
    }

    #[test]
    fn a_pass_carrying_new_findings_fails_as_reject() {
        let pass = json!({ "variant": "Pass", "code_findings": [finding()], "per_lane": [] });
        let empty = json!({ "variant": "Pass", "per_lane": [] });
        assert_eq!(outcome(&pass, &empty), ReportKind::Reject);
    }

    #[test]
    fn an_unrecognised_report_fails_as_input_error() {
        let unknown = json!({ "variant": "Bogus" });
        assert_eq!(outcome(&unknown, &unknown), ReportKind::InputError);
    }
}
