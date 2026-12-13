use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;
use thiserror::Error;
use titania_core::{Report, catalog_rows};

pub const SARIF_SCHEMA_URL: &str = "https://json.schemastore.org/sarif-2.1.0.json";
pub const SARIF_VERSION: &str = "2.1.0";
const TOOL_NAME: &str = "titania";
const TOOL_INFO_URI: &str = "https://github.com/lprior-repo/titania";

#[derive(Debug, Error)]
pub enum SarifError {
    #[error("failed to parse report JSON for SARIF conversion: {0}")]
    ParseReport(#[source] serde_json::Error),
    #[error("failed to serialize SARIF 2.1.0 output: {0}")]
    Serialize(#[source] serde_json::Error),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifLog {
    #[serde(rename = "$schema")]
    pub schema: String,
    pub version: String,
    pub runs: Vec<SarifRun>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifRun {
    pub tool: SarifTool,
    pub results: Vec<SarifResult>,
    pub invocations: Vec<SarifInvocation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifTool {
    pub driver: SarifDriver,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifDriver {
    pub name: String,
    pub version: String,
    pub information_uri: String,
    pub rules: Vec<SarifRule>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifRule {
    pub id: String,
    pub short_description: SarifMessage,
    pub full_description: SarifMessage,
    pub default_configuration: SarifRuleConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifRuleConfig {
    pub level: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifMessage {
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifResult {
    pub rule_id: String,
    pub level: String,
    pub message: SarifMessage,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub locations: Vec<SarifLocation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifLocation {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub physical_location: Option<SarifPhysicalLocation>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub logical_locations: Vec<SarifLogicalLocation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifPhysicalLocation {
    pub artifact_location: SarifArtifactLocation,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<SarifRegion>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifArtifactLocation {
    pub uri: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifRegion {
    pub start_line: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_column: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_column: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifLogicalLocation {
    pub name: String,
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifInvocation {
    pub execution_successful: bool,
}

pub fn render_sarif_report(report: &Report, tool_version: &str) -> Result<String, SarifError> {
    let report_json = serde_json::to_string(report).map_err(SarifError::Serialize)?;
    render_sarif_from_report_json(&report_json, tool_version)
}

pub fn render_sarif_from_report_json(
    report_json: &str,
    tool_version: &str,
) -> Result<String, SarifError> {
    let parsed: Value = serde_json::from_str(report_json).map_err(SarifError::ParseReport)?;
    let log = build_sarif_log(&parsed, tool_version);
    serde_json::to_string_pretty(&log).map_err(SarifError::Serialize)
}

#[must_use]
pub fn build_sarif_log(report: &Value, tool_version: &str) -> SarifLog {
    let variant = report.get("variant").and_then(Value::as_str).map_or("Unknown", |v| v);
    let results = collect_results(report, variant);
    let rules = collect_rules(&results);
    let execution_successful = variant == "Pass";
    SarifLog {
        schema: SARIF_SCHEMA_URL.to_owned(),
        version: SARIF_VERSION.to_owned(),
        runs: vec![SarifRun {
            tool: SarifTool {
                driver: SarifDriver {
                    name: TOOL_NAME.to_owned(),
                    version: tool_version.to_owned(),
                    information_uri: TOOL_INFO_URI.to_owned(),
                    rules,
                },
            },
            results,
            invocations: vec![SarifInvocation { execution_successful }],
        }],
    }
}

fn collect_results(report: &Value, variant: &str) -> Vec<SarifResult> {
    match variant {
        "Reject" => collect_reject_results(report),
        "PolicyError" => collect_diagnostic_results(report, "TITANIA_POLICY_ERROR"),
        "InputError" => collect_diagnostic_results(report, "TITANIA_INPUT_ERROR"),
        _ => Vec::new(),
    }
}

fn collect_reject_results(report: &Value) -> Vec<SarifResult> {
    let findings = report
        .get("code_findings")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |items| items.iter().map(finding_to_sarif).collect());
    let failures = report
        .get("gate_failures")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |items| items.iter().map(gate_failure_to_sarif).collect());
    findings.into_iter().chain(failures).collect()
}

fn collect_diagnostic_results(report: &Value, default_rule: &str) -> Vec<SarifResult> {
    report.get("diagnostics").and_then(Value::as_array).map_or_else(Vec::new, |items| {
        items.iter().map(|item| diagnostic_to_sarif(item, default_rule)).collect()
    })
}

fn finding_to_sarif(finding: &Value) -> SarifResult {
    let rule_id =
        finding.get("rule_id").and_then(Value::as_str).map_or("TITANIA_UNKNOWN_RULE", |v| v);
    let level = match finding.get("effect").and_then(Value::as_str) {
        Some("Informational") => "note",
        _ => "error",
    };
    let message = finding.get("message").and_then(Value::as_str).map_or("finding reported", |v| v);
    let locations = finding.get("location").map_or_else(Vec::new, location_to_sarif);
    SarifResult {
        rule_id: rule_id.to_owned(),
        level: level.to_owned(),
        message: SarifMessage { text: message.to_owned() },
        locations,
    }
}

fn gate_failure_to_sarif(failure: &Value) -> SarifResult {
    let (rule_id, message) = extract_failure_info(failure);
    SarifResult {
        rule_id,
        level: "error".to_owned(),
        message: SarifMessage { text: message },
        locations: vec![workspace_location()],
    }
}

fn extract_failure_info(failure: &Value) -> (String, String) {
    let Some(obj) = failure.as_object() else {
        return ("TITANIA_GATE_FAILURE".to_owned(), failure.to_string());
    };
    let Some((variant, payload)) = obj.iter().next() else {
        return ("TITANIA_GATE_FAILURE".to_owned(), "gate failure".to_owned());
    };
    let rule_id = format!("TITANIA_GATE_{}", to_screaming_snake(variant));
    let reason = payload
        .get("reason")
        .and_then(Value::as_str)
        .map_or_else(|| payload.to_string(), str::to_owned);
    (rule_id, reason)
}

fn diagnostic_to_sarif(diag: &Value, default_rule: &str) -> SarifResult {
    let rule_id = diag.get("code").and_then(Value::as_str).map_or(default_rule, |v| v);
    let message =
        diag.get("message").and_then(Value::as_str).map_or_else(|| diag.to_string(), str::to_owned);
    let locations = diag
        .get("file")
        .or_else(|| diag.get("path"))
        .and_then(Value::as_str)
        .map_or_else(|| vec![workspace_location()], |path| vec![file_location(path)]);
    SarifResult {
        rule_id: rule_id.to_owned(),
        level: "error".to_owned(),
        message: SarifMessage { text: message },
        locations,
    }
}

fn location_to_sarif(location: &Value) -> Vec<SarifLocation> {
    if location.as_str() == Some("Workspace") {
        return vec![workspace_location()];
    }
    if let Some(span) = location.get("Span") {
        return vec![span_to_sarif(span)];
    }
    if let Some(manifest) = location.get("Manifest") {
        return manifest_to_sarif(manifest);
    }
    if let Some(dep) = location.get("Dependency") {
        return vec![logical_location(dep, "crate_name", "version", "package")];
    }
    if let Some(tool) = location.get("Tool") {
        return vec![logical_location(tool, "name", "version", "tool")];
    }
    vec![workspace_location()]
}

fn span_to_sarif(span: &Value) -> SarifLocation {
    let file = span.get("file").and_then(Value::as_str).map_or(".", |v| v);
    let start_line = json_u32(span, "line_start").max(1);
    let start_column = Some(json_u32(span, "col_start").max(1));
    let end_line = Some(json_u32(span, "line_end").max(start_line));
    let end_column = Some(json_u32(span, "col_end").max(1));
    SarifLocation {
        physical_location: Some(SarifPhysicalLocation {
            artifact_location: SarifArtifactLocation { uri: file.to_owned() },
            region: Some(SarifRegion { start_line, start_column, end_line, end_column }),
        }),
        logical_locations: Vec::new(),
    }
}

fn manifest_to_sarif(manifest: &Value) -> Vec<SarifLocation> {
    let file = manifest.get("file").and_then(Value::as_str).map_or("Cargo.toml", |v| v);
    vec![file_location(file)]
}

fn logical_location(
    payload: &Value,
    name_key: &str,
    version_key: &str,
    kind: &str,
) -> SarifLocation {
    let name = payload.get(name_key).and_then(Value::as_str).map_or("unknown", |v| v);
    let version = payload.get(version_key).and_then(Value::as_str).map_or("unknown", |v| v);
    SarifLocation {
        physical_location: None,
        logical_locations: vec![SarifLogicalLocation {
            name: format!("{name}@{version}"),
            kind: kind.to_owned(),
        }],
    }
}

fn file_location(uri: &str) -> SarifLocation {
    SarifLocation {
        physical_location: Some(SarifPhysicalLocation {
            artifact_location: SarifArtifactLocation { uri: uri.to_owned() },
            region: None,
        }),
        logical_locations: Vec::new(),
    }
}

fn workspace_location() -> SarifLocation {
    file_location(".")
}

fn json_u32(obj: &Value, key: &str) -> u32 {
    obj.get(key).and_then(Value::as_u64).map_or(1, |n| u32::try_from(n).map_or(1, |v| v))
}

type CatalogLookup<'a> = BTreeMap<&'a str, (&'a str, &'a str, &'a str)>;

fn collect_rules(results: &[SarifResult]) -> Vec<SarifRule> {
    let catalog: CatalogLookup<'_> = catalog_rows()
        .iter()
        .map(|row| (row.rule_id, (row.pattern, row.description, row.effect)))
        .collect();
    let mut rules: BTreeMap<&str, SarifRule> = BTreeMap::new();
    for result in results {
        let _ = rules
            .entry(result.rule_id.as_str())
            .or_insert_with(|| build_rule_descriptor(&result.rule_id, &result.level, &catalog));
    }
    rules.into_values().collect()
}

fn effect_to_level(effect: &str) -> &'static str {
    if effect == "Informational" { "note" } else { "error" }
}

fn build_rule_descriptor(
    rule_id: &str,
    fallback_level: &str,
    catalog: &CatalogLookup<'_>,
) -> SarifRule {
    let (short_desc, full_desc, level) = match catalog.get(rule_id) {
        Some((pattern, description, effect)) => {
            ((*pattern).to_owned(), (*description).to_owned(), effect_to_level(effect).to_owned())
        }
        None => (
            format!("Titania rule {rule_id}"),
            format!("Diagnostic emitted by Titania rule {rule_id}."),
            fallback_level.to_owned(),
        ),
    };
    SarifRule {
        id: rule_id.to_owned(),
        short_description: SarifMessage { text: short_desc },
        full_description: SarifMessage { text: full_desc },
        default_configuration: SarifRuleConfig { level },
    }
}

fn to_screaming_snake(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    input.chars().enumerate().for_each(|(idx, ch)| push_screaming_char(&mut out, idx, ch));
    out
}

fn push_screaming_char(out: &mut String, idx: usize, ch: char) {
    if idx > 0 && ch.is_ascii_uppercase() {
        out.push('_');
    }
    out.push(ch.to_ascii_uppercase());
}
