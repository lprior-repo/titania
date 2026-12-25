use std::borrow::Cow;

use serde::de::Error as _;
use serde_json::{Map, Value};

use crate::report_shape::{check_report_shape, shape_defect};

pub(crate) struct DiagnosticLabels {
    pub(crate) rule: &'static str,
    pub(crate) kind: &'static str,
    pub(crate) class: &'static str,
    pub(crate) name: &'static str,
}

const POLICY_LABELS: DiagnosticLabels = DiagnosticLabels {
    rule: "TITANIA_POLICY_ERROR",
    kind: "policy_error",
    class: "titania.policy",
    name: "PolicyError",
};

const INPUT_LABELS: DiagnosticLabels = DiagnosticLabels {
    rule: "TITANIA_INPUT_ERROR",
    kind: "input_error",
    class: "titania.input",
    name: "InputError",
};

pub(crate) struct ReportItems<'a> {
    pub(crate) findings: Vec<&'a Value>,
    pub(crate) failures: Vec<&'a Value>,
    pub(crate) diagnostics: Vec<Cow<'a, Value>>,
    pub(crate) labels: &'static DiagnosticLabels,
}

impl ReportItems<'_> {
    pub(crate) fn has_blocker(&self) -> bool {
        !self.failures.is_empty()
            || !self.diagnostics.is_empty()
            || self.findings.iter().any(|finding| is_rejecting(finding))
    }
}

pub(crate) fn parse_for_render(report_json: &str) -> Result<Value, serde_json::Error> {
    let report: Value = serde_json::from_str(report_json)?;
    check_report_shape(&report).map_err(serde_json::Error::custom)?;
    Ok(report)
}

pub(crate) fn is_rejecting(finding: &Value) -> bool {
    finding.get("effect").and_then(Value::as_str) != Some("Informational")
}

pub(crate) fn list<'a>(report: &'a Value, field: &str) -> &'a [Value] {
    report.get(field).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn message_only(message: String) -> Value {
    Value::Object(Map::from_iter([(String::from("message"), Value::String(message))]))
}

pub(crate) fn listed_items(report: &Value) -> ReportItems<'_> {
    let variant = report.get("variant").and_then(Value::as_str);
    let defect = shape_defect(report).map(|error| Cow::Owned(message_only(error.to_string())));
    ReportItems {
        findings: list(report, "code_findings").iter().collect(),
        failures: list(report, "gate_failures").iter().collect(),
        diagnostics: list(report, "diagnostics").iter().map(Cow::Borrowed).chain(defect).collect(),
        labels: labels_for(variant),
    }
}

fn labels_for(variant: Option<&str>) -> &'static DiagnosticLabels {
    match variant {
        Some("Pass" | "Reject" | "PolicyError") => &POLICY_LABELS,
        _ => &INPUT_LABELS,
    }
}

pub(crate) fn report_items(report: &Value) -> ReportItems<'_> {
    let mut items = listed_items(report);
    if report.get("variant").and_then(Value::as_str) == Some("Pass") {
        let outcomes = || list(report, "per_lane").iter().filter_map(|entry| entry.get("outcome"));
        items.failures.extend(outcomes().filter_map(|outcome| outcome.get("Failed")));
        items.findings.extend(
            outcomes()
                .flat_map(|outcome| list(outcome, "Findings"))
                .filter(|finding| is_rejecting(finding)),
        );
    }
    items
}

pub(crate) fn failure_title_and_detail(failure: &Value) -> (String, String) {
    let Some(obj) = failure.as_object() else {
        return (String::from("TITANIA_GATE_FAILURE"), failure.to_string());
    };
    let Some((variant, payload)) = obj.iter().next() else {
        return (String::from("TITANIA_GATE_FAILURE"), String::from("gate failure"));
    };
    let title = format!("GATE_{}_{}", variant.to_ascii_uppercase(), failure_tool(failure));
    let detail = payload
        .get("reason")
        .or_else(|| payload.get("evidence"))
        .and_then(Value::as_str)
        .map_or_else(|| payload.to_string(), str::to_owned);
    (title, detail)
}

pub(crate) fn failure_tool(failure: &Value) -> &str {
    failure
        .as_object()
        .and_then(|obj| obj.values().next())
        .and_then(|payload| payload.get("tool"))
        .and_then(Value::as_str)
        .map_or("gate", |tool| tool)
}
