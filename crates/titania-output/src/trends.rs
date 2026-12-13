use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::report_shape::{ReportShapeError, check_report_shape};

#[derive(Debug, Error)]
pub enum TrendError {
    #[error("trend analysis requires at least one report")]
    EmptySeries,
    #[error("failed to parse report JSON at index {index}: {source}")]
    ParseReport { index: usize, source: serde_json::Error },
    #[error("trend input at index {index} ({label}): {source}")]
    InvalidReport { index: usize, label: String, source: ReportShapeError },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrendPoint {
    pub index: usize,
    pub label: String,
    pub variant: String,
    pub findings: usize,
    pub gate_failures: usize,
    pub delta_findings: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistentRule {
    pub rule_id: String,
    pub appearances: usize,
    pub total_hits: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrendReport {
    pub snapshot_count: usize,
    pub first_findings: usize,
    pub latest_findings: usize,
    pub peak_findings: usize,
    pub net_delta: i64,
    pub is_monotonically_improving: bool,
    pub points: Vec<TrendPoint>,
    pub persistent_rules: Vec<PersistentRule>,
}

pub fn analyze_trend_jsons(inputs: &[(String, String)]) -> Result<TrendReport, TrendError> {
    if inputs.is_empty() {
        return Err(TrendError::EmptySeries);
    }
    let parsed: Vec<(String, Value)> = inputs
        .iter()
        .enumerate()
        .map(|(index, (label, raw))| {
            let value: Value = serde_json::from_str(raw)
                .map_err(|source| TrendError::ParseReport { index, source })?;
            check_report_shape(&value).map_err(|source| TrendError::InvalidReport {
                index,
                label: label.clone(),
                source,
            })?;
            Ok((label.clone(), value))
        })
        .collect::<Result<Vec<_>, TrendError>>()?;
    analyze_trend_values(&parsed)
}

pub fn analyze_trend_values(inputs: &[(String, Value)]) -> Result<TrendReport, TrendError> {
    if inputs.is_empty() {
        return Err(TrendError::EmptySeries);
    }
    let mut points: Vec<TrendPoint> = Vec::with_capacity(inputs.len());
    let mut rule_stats: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut prev_findings: Option<usize> = None;
    let mut monotonic = true;
    let mut peak: usize = 0;

    for (index, (label, val)) in inputs.iter().enumerate() {
        let point = build_point(index, label, val, prev_findings);
        monotonic &= prev_findings.is_none_or(|prev| point.findings <= prev);
        peak = peak.max(point.findings);
        prev_findings = Some(point.findings);
        accumulate_rules(val, &mut rule_stats);
        points.push(point);
    }

    let first_findings = points.first().map_or(0, |p| p.findings);
    let latest_findings = points.last().map_or(0, |p| p.findings);
    let net_delta = signed_diff(latest_findings, first_findings);
    let persistent_rules = build_persistent_rules(rule_stats);

    Ok(TrendReport {
        snapshot_count: points.len(),
        first_findings,
        latest_findings,
        peak_findings: peak,
        net_delta,
        is_monotonically_improving: monotonic,
        points,
        persistent_rules,
    })
}

fn build_point(index: usize, label: &str, val: &Value, prev: Option<usize>) -> TrendPoint {
    let variant = val.get("variant").and_then(Value::as_str).map_or("Unknown", |v| v).to_owned();
    let findings = val.get("code_findings").and_then(Value::as_array).map_or(0, Vec::len);
    let gate_failures = val.get("gate_failures").and_then(Value::as_array).map_or(0, Vec::len);
    let delta_findings = prev.map_or(0, |prior| signed_diff(findings, prior));
    TrendPoint { index, label: label.to_owned(), variant, findings, gate_failures, delta_findings }
}

fn signed_diff(curr: usize, prev: usize) -> i64 {
    let c = i64::try_from(curr).map_or(i64::MAX, |v| v);
    let p = i64::try_from(prev).map_or(i64::MAX, |v| v);
    c.saturating_sub(p)
}

fn accumulate_rules(val: &Value, stats: &mut BTreeMap<String, (usize, usize)>) {
    let Some(findings) = val.get("code_findings").and_then(Value::as_array) else {
        return;
    };
    let mut local_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for item in findings {
        let rule =
            item.get("rule_id").and_then(Value::as_str).map_or("TITANIA_UNKNOWN_RULE", |v| v);
        let entry = local_counts.entry(rule).or_insert(0);
        *entry = entry.saturating_add(1);
    }
    for (rule, hits) in local_counts {
        record_rule_hits(stats, rule, hits);
    }
}

fn record_rule_hits(stats: &mut BTreeMap<String, (usize, usize)>, rule: &str, hits: usize) {
    let entry = stats.entry(rule.to_owned()).or_insert((0, 0));
    entry.0 = entry.0.saturating_add(1);
    entry.1 = entry.1.saturating_add(hits);
}

fn build_persistent_rules(stats: BTreeMap<String, (usize, usize)>) -> Vec<PersistentRule> {
    let mut rows: Vec<PersistentRule> = stats
        .into_iter()
        .map(|(rule_id, (appearances, total_hits))| PersistentRule {
            rule_id,
            appearances,
            total_hits,
        })
        .collect();
    rows.sort_by(|a, b| {
        b.appearances
            .cmp(&a.appearances)
            .then_with(|| b.total_hits.cmp(&a.total_hits))
            .then_with(|| a.rule_id.cmp(&b.rule_id))
    });
    rows
}

#[must_use]
pub fn render_trend_human(report: &TrendReport) -> String {
    let mut lines = vec![format!(
        "Titania Trend ({} snapshots): first={}, latest={}, peak={}, net_delta={:+}, monotonic_improving={}",
        report.snapshot_count,
        report.first_findings,
        report.latest_findings,
        report.peak_findings,
        report.net_delta,
        report.is_monotonically_improving,
    )];
    for pt in &report.points {
        lines.push(format!(
            "  [{}] {}: variant={} findings={} ({:+}) gate_failures={}",
            pt.index, pt.label, pt.variant, pt.findings, pt.delta_findings, pt.gate_failures
        ));
    }
    lines.join("\n")
}

#[must_use]
pub fn render_trend_markdown(report: &TrendReport) -> String {
    let mut lines = vec![
        String::from("## Titania Quality Trend\n"),
        format!(
            "- **Snapshots:** {}\n- **First -> Latest:** {} -> {} ({:+})\n- **Peak Findings:** {}\n- **Monotonically Improving:** {}\n",
            report.snapshot_count,
            report.first_findings,
            report.latest_findings,
            report.net_delta,
            report.peak_findings,
            report.is_monotonically_improving,
        ),
        String::from("| # | Snapshot | Variant | Findings | Delta | Gate Failures |"),
        String::from("| --- | --- | --- | --- | --- | --- |"),
    ];
    for pt in &report.points {
        let label = pt.label.replace('|', "\\|").replace('`', "'").replace(['\n', '\r'], " ");
        lines.push(format!(
            "| {} | `{}` | {} | {} | {:+} | {} |",
            pt.index, label, pt.variant, pt.findings, pt.delta_findings, pt.gate_failures
        ));
    }
    lines.join("\n")
}
