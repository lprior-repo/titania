use std::{collections::BTreeMap, iter};

use serde::Serialize;
use serde_json::Value;
use thiserror::Error;
use titania_core::Digest;

use crate::report_shape::{
    ReportInputError, parse_report_json, report_kind_from_name, report_kind_severity,
};

#[derive(Debug, Error)]
pub enum ReportDiffError {
    #[error("baseline report: {0}")]
    InvalidBaseline(ReportInputError),
    #[error("current report: {0}")]
    InvalidCurrent(ReportInputError),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiffFindingEntry {
    pub fingerprint: String,
    pub rule_id: String,
    pub effect: String,
    pub location: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReportDiff {
    pub baseline_variant: String,
    pub current_variant: String,
    pub regression: bool,
    pub unchanged_findings: usize,
    pub added_findings: Vec<DiffFindingEntry>,
    pub resolved_findings: Vec<DiffFindingEntry>,
    pub added_gate_failures: Vec<String>,
    pub resolved_gate_failures: Vec<String>,
}

struct FindingComparison {
    added: Vec<DiffFindingEntry>,
    resolved: Vec<DiffFindingEntry>,
    unchanged: usize,
}

pub fn diff_report_json(
    baseline_json: &str,
    current_json: &str,
) -> Result<ReportDiff, ReportDiffError> {
    let baseline = parse_report_json(baseline_json).map_err(ReportDiffError::InvalidBaseline)?;
    let current = parse_report_json(current_json).map_err(ReportDiffError::InvalidCurrent)?;
    Ok(diff_report_values(&baseline, &current))
}

#[must_use]
pub fn diff_report_values(baseline: &Value, current: &Value) -> ReportDiff {
    let baseline_variant =
        baseline.get("variant").and_then(Value::as_str).map_or("Unknown", |v| v).to_owned();
    let current_variant =
        current.get("variant").and_then(Value::as_str).map_or("Unknown", |v| v).to_owned();

    let base_findings = index_findings(baseline);
    let curr_findings = index_findings(current);
    let cmp = compare_findings(&base_findings, &curr_findings);

    let base_failures = index_failures(baseline);
    let curr_failures = index_failures(current);
    let (added_gate_failures, resolved_gate_failures) =
        compare_failures(&base_failures, &curr_failures);

    let regression = !cmp.added.is_empty()
        || !added_gate_failures.is_empty()
        || variant_worsened(&baseline_variant, &current_variant);
    ReportDiff {
        baseline_variant,
        current_variant,
        regression,
        unchanged_findings: cmp.unchanged,
        added_findings: cmp.added,
        resolved_findings: cmp.resolved,
        added_gate_failures,
        resolved_gate_failures,
    }
}

#[must_use]
pub fn variant_worsened(baseline_variant: &str, current_variant: &str) -> bool {
    variant_rank(current_variant) > variant_rank(baseline_variant)
}

fn variant_rank(variant: &str) -> u8 {
    report_kind_from_name(variant).map_or(u8::MAX, report_kind_severity)
}

pub fn render_diff_json(diff: &ReportDiff) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(diff)
}

#[must_use]
pub fn render_diff_human(diff: &ReportDiff) -> String {
    let mut lines = vec![format!(
        "Baseline: {} -> Current: {}\nRegression: {}\nFindings: +{} added, -{} resolved, {} unchanged\nGate failures: +{} added, -{} resolved\n",
        diff.baseline_variant,
        diff.current_variant,
        diff.regression,
        diff.added_findings.len(),
        diff.resolved_findings.len(),
        diff.unchanged_findings,
        diff.added_gate_failures.len(),
        diff.resolved_gate_failures.len(),
    )];
    for item in &diff.added_findings {
        lines.push(format!("  + [{}] {}: {}\n", item.rule_id, item.location, item.message));
    }
    for item in &diff.resolved_findings {
        lines.push(format!("  - [{}] {}: {}\n", item.rule_id, item.location, item.message));
    }
    lines.concat()
}

#[must_use]
pub fn render_diff_markdown(diff: &ReportDiff) -> String {
    let status = if diff.regression { "Regression detected" } else { "No regressions" };
    let mut lines = vec![format!(
        "## Titania Diff: {status}\n\n- **Baseline**: `{}` -> **Current**: `{}`\n- **Added findings**: {}\n- **Resolved findings**: {}\n- **Unchanged findings**: {}\n- **Added gate failures**: {}\n- **Resolved gate failures**: {}\n",
        diff.baseline_variant,
        diff.current_variant,
        diff.added_findings.len(),
        diff.resolved_findings.len(),
        diff.unchanged_findings,
        diff.added_gate_failures.len(),
        diff.resolved_gate_failures.len(),
    )];
    append_markdown_section(&mut lines, "Added Findings", &diff.added_findings);
    append_markdown_section(&mut lines, "Resolved Findings", &diff.resolved_findings);
    lines.concat()
}

fn append_markdown_section(lines: &mut Vec<String>, title: &str, items: &[DiffFindingEntry]) {
    if items.is_empty() {
        return;
    }
    lines.push(format!("\n### {title}\n\n"));
    for item in items {
        lines.push(format!("- `{}` (`{}`): {}\n", item.rule_id, item.location, item.message));
    }
}

fn index_findings(report: &Value) -> BTreeMap<String, (usize, DiffFindingEntry)> {
    let mut map: BTreeMap<String, (usize, DiffFindingEntry)> = BTreeMap::new();
    let Some(items) = report.get("code_findings").and_then(Value::as_array) else {
        return map;
    };
    for finding in items {
        insert_indexed_finding(&mut map, finding);
    }
    map
}

fn insert_indexed_finding(map: &mut BTreeMap<String, (usize, DiffFindingEntry)>, finding: &Value) {
    let entry = build_finding_entry(finding);
    let fp = entry.fingerprint.clone();
    let slot = map.entry(fp).or_insert((0, entry));
    slot.0 = slot.0.saturating_add(1);
}

fn compare_findings(
    base: &BTreeMap<String, (usize, DiffFindingEntry)>,
    curr: &BTreeMap<String, (usize, DiffFindingEntry)>,
) -> FindingComparison {
    let unchanged: usize = curr
        .iter()
        .map(|(fp, (curr_count, _))| base.get(fp).map_or(0, |(c, _)| *c).min(*curr_count))
        .fold(0usize, usize::saturating_add);
    let added: Vec<DiffFindingEntry> = curr
        .iter()
        .flat_map(|(fp, (curr_count, entry))| {
            let base_count = base.get(fp).map_or(0, |(c, _)| *c);
            iter::repeat_n(entry.clone(), curr_count.saturating_sub(base_count))
        })
        .collect();
    let resolved: Vec<DiffFindingEntry> = base
        .iter()
        .flat_map(|(fp, (base_count, entry))| {
            let curr_count = curr.get(fp).map_or(0, |(c, _)| *c);
            iter::repeat_n(entry.clone(), base_count.saturating_sub(curr_count))
        })
        .collect();
    FindingComparison { added, resolved, unchanged }
}

fn index_failures(report: &Value) -> BTreeMap<String, usize> {
    let mut map: BTreeMap<String, usize> = BTreeMap::new();
    let Some(items) = report.get("gate_failures").and_then(Value::as_array) else {
        return map;
    };
    for failure in items {
        let sig = failure.to_string();
        let count = map.entry(sig).or_insert(0);
        *count = count.saturating_add(1);
    }
    map
}

fn compare_failures(
    base: &BTreeMap<String, usize>,
    curr: &BTreeMap<String, usize>,
) -> (Vec<String>, Vec<String>) {
    let added: Vec<String> = curr
        .iter()
        .flat_map(|(sig, curr_count)| {
            let base_count = base.get(sig).copied().map_or(0, |v| v);
            iter::repeat_n(sig.clone(), curr_count.saturating_sub(base_count))
        })
        .collect();
    let resolved: Vec<String> = base
        .iter()
        .flat_map(|(sig, base_count)| {
            let curr_count = curr.get(sig).copied().map_or(0, |v| v);
            iter::repeat_n(sig.clone(), base_count.saturating_sub(curr_count))
        })
        .collect();
    (added, resolved)
}

fn build_finding_entry(finding: &Value) -> DiffFindingEntry {
    let rule_id =
        finding.get("rule_id").and_then(Value::as_str).map_or("TITANIA_UNKNOWN_RULE", |v| v);
    let effect = finding.get("effect").and_then(Value::as_str).map_or("Reject", |v| v);
    let message = finding.get("message").and_then(Value::as_str).map_or("finding reported", |v| v);
    let location = finding.get("location").map_or_else(|| String::from("workspace"), format_loc);
    let key = format!("{rule_id}\0{effect}\0{location}\0{message}");
    let fingerprint = Digest::from_bytes(key.as_bytes()).as_hex().to_owned();
    DiffFindingEntry {
        fingerprint,
        rule_id: rule_id.to_owned(),
        effect: effect.to_owned(),
        location,
        message: message.to_owned(),
    }
}

fn format_loc(location: &Value) -> String {
    if let Some(span) = location.get("Span") {
        let file = span
            .get("file")
            .or_else(|| span.get("path"))
            .and_then(Value::as_str)
            .map_or("workspace", |v| v);
        let line = span.get("line_start").and_then(Value::as_u64).map_or(1, |v| v);
        let col = span.get("col_start").and_then(Value::as_u64).map_or(0, |v| v).saturating_add(1);
        return format!("{file}:{line}:{col}");
    }
    if let Some(manifest) = location.get("Manifest") {
        let file = manifest
            .get("file")
            .or_else(|| manifest.get("path"))
            .and_then(Value::as_str)
            .map_or("Cargo.toml", |v| v);
        return file.to_owned();
    }
    String::from("workspace")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{diff_report_values, variant_worsened};

    fn report(variant: &str) -> serde_json::Value {
        json!({ "variant": variant, "code_findings": [], "gate_failures": [], "per_lane": [], "diagnostics": [] })
    }

    #[test]
    fn a_more_severe_current_variant_is_a_regression_without_new_findings() {
        let worsened = [
            ("Pass", "Reject"),
            ("Pass", "PolicyError"),
            ("Pass", "InputError"),
            ("Reject", "PolicyError"),
            ("Reject", "InputError"),
            ("PolicyError", "InputError"),
        ];
        let flags: Vec<bool> = worsened
            .iter()
            .map(|(base, curr)| diff_report_values(&report(base), &report(curr)).regression)
            .collect();
        assert_eq!(flags, vec![true; worsened.len()]);
    }

    #[test]
    fn an_equal_or_less_severe_current_variant_is_not_a_regression() {
        let kept = [
            ("Pass", "Pass"),
            ("Reject", "Reject"),
            ("Reject", "Pass"),
            ("PolicyError", "Reject"),
            ("InputError", "PolicyError"),
            ("InputError", "Pass"),
        ];
        let flags: Vec<bool> = kept
            .iter()
            .map(|(base, curr)| diff_report_values(&report(base), &report(curr)).regression)
            .collect();
        assert_eq!(flags, vec![false; kept.len()]);
    }

    #[test]
    fn an_unknown_current_variant_counts_as_worse_than_any_known_one() {
        assert!(variant_worsened("InputError", "Unknown"));
        assert!(!variant_worsened("Unknown", "Pass"));
    }
}
