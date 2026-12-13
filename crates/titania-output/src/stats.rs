use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;
use thiserror::Error;

use crate::report_shape::{ReportShapeError, check_report_shape};

#[derive(Debug, Error)]
pub enum ReportStatsError {
    #[error("failed to parse report JSON for stats: {0}")]
    ParseReport(#[from] serde_json::Error),
    #[error(transparent)]
    InvalidReport(#[from] ReportShapeError),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReportStats {
    pub variant: String,
    pub total_findings: usize,
    pub rejecting_findings: usize,
    pub informational_findings: usize,
    pub gate_failure_count: usize,
    pub by_rule: BTreeMap<String, usize>,
    pub by_lane: BTreeMap<String, usize>,
    pub by_file: BTreeMap<String, usize>,
    pub lane_statuses: BTreeMap<String, String>,
}

pub fn stats_from_report_json(report_json: &str) -> Result<ReportStats, ReportStatsError> {
    let parsed: Value = serde_json::from_str(report_json)?;
    check_report_shape(&parsed)?;
    Ok(compute_report_stats(&parsed))
}

#[must_use]
pub fn compute_report_stats(report: &Value) -> ReportStats {
    let variant = report.get("variant").and_then(Value::as_str).map_or("Unknown", |v| v).to_owned();
    let gate_failure_count =
        report.get("gate_failures").and_then(Value::as_array).map_or(0, Vec::len);
    let findings = report.get("code_findings").and_then(Value::as_array);
    let counts = tally_findings(findings);
    let lane_statuses = collect_lane_statuses(report);

    ReportStats {
        variant,
        total_findings: counts.total,
        rejecting_findings: counts.rejecting,
        informational_findings: counts.informational,
        gate_failure_count,
        by_rule: counts.by_rule,
        by_lane: counts.by_lane,
        by_file: counts.by_file,
        lane_statuses,
    }
}

pub fn render_stats_json(stats: &ReportStats) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(stats)
}

#[must_use]
pub fn render_stats_human(stats: &ReportStats) -> String {
    let mut lines = vec![format!(
        "Report variant: {}\nTotal findings: {} (rejecting={}, informational={})\nGate failures: {}\n",
        stats.variant,
        stats.total_findings,
        stats.rejecting_findings,
        stats.informational_findings,
        stats.gate_failure_count,
    )];
    append_map_section(&mut lines, "By rule:", &stats.by_rule);
    append_map_section(&mut lines, "By lane:", &stats.by_lane);
    append_map_section(&mut lines, "By file:", &stats.by_file);
    lines.concat()
}

fn append_map_section(lines: &mut Vec<String>, title: &str, map: &BTreeMap<String, usize>) {
    if map.is_empty() {
        return;
    }
    lines.push(format!("{title}\n"));
    for (key, count) in map {
        lines.push(format!("  {key}: {count}\n"));
    }
}

struct FindingTally {
    total: usize,
    rejecting: usize,
    informational: usize,
    by_rule: BTreeMap<String, usize>,
    by_lane: BTreeMap<String, usize>,
    by_file: BTreeMap<String, usize>,
}

fn tally_findings(findings: Option<&Vec<Value>>) -> FindingTally {
    let mut tally = FindingTally {
        total: 0,
        rejecting: 0,
        informational: 0,
        by_rule: BTreeMap::new(),
        by_lane: BTreeMap::new(),
        by_file: BTreeMap::new(),
    };
    let Some(items) = findings else {
        return tally;
    };
    for item in items {
        record_finding(&mut tally, item);
    }
    tally
}

fn record_finding(tally: &mut FindingTally, finding: &Value) {
    tally.total = tally.total.saturating_add(1);
    if finding.get("effect").and_then(Value::as_str) == Some("Informational") {
        tally.informational = tally.informational.saturating_add(1);
    } else {
        tally.rejecting = tally.rejecting.saturating_add(1);
    }
    let rule = finding.get("rule_id").and_then(Value::as_str).map_or("UNKNOWN", |v| v);
    increment(&mut tally.by_rule, rule);
    let lane = finding.get("lane").and_then(Value::as_str).map_or("unknown", |v| v);
    increment(&mut tally.by_lane, lane);
    let file = extract_file(finding.get("location"));
    increment(&mut tally.by_file, &file);
}

fn increment(map: &mut BTreeMap<String, usize>, key: &str) {
    let slot = map.entry(key.to_owned()).or_insert(0);
    *slot = slot.saturating_add(1);
}

fn extract_file(location: Option<&Value>) -> String {
    let Some(loc) = location else {
        return String::from("workspace");
    };
    if let Some(span) = loc.get("Span") {
        return span
            .get("file")
            .or_else(|| span.get("path"))
            .and_then(Value::as_str)
            .map_or("workspace", |v| v)
            .to_owned();
    }
    if let Some(manifest) = loc.get("Manifest") {
        return manifest
            .get("file")
            .or_else(|| manifest.get("path"))
            .and_then(Value::as_str)
            .map_or("Cargo.toml", |v| v)
            .to_owned();
    }
    String::from("workspace")
}

fn collect_lane_statuses(report: &Value) -> BTreeMap<String, String> {
    let Some(entries) = report.get("per_lane").and_then(Value::as_array) else {
        return BTreeMap::new();
    };
    entries
        .iter()
        .map(|entry| {
            let lane = entry.get("lane").and_then(Value::as_str).map_or("lane", |v| v);
            (lane.to_owned(), lane_status_label(entry.get("outcome")))
        })
        .collect()
}

fn lane_status_label(outcome: Option<&Value>) -> String {
    let Some(val) = outcome else {
        return String::from("Clean");
    };
    if val.get("Clean").is_some() {
        return String::from("Clean");
    }
    if val.get("Skipped").is_some() {
        return String::from("Skipped");
    }
    if val.get("Failed").is_some() {
        return String::from("Failed");
    }
    if val.get("Findings").is_some() {
        return String::from("Findings");
    }
    String::from("Unknown")
}
