use std::collections::BTreeSet;

use proptest::prelude::*;
use serde_json::{Value, json};
use titania_output::sarif::{
    SARIF_SCHEMA_URL, SARIF_VERSION, build_sarif_log, render_sarif_from_report_json,
};

#[test]
fn pass_report_produces_valid_empty_sarif_log() {
    let input = json!({
        "variant": "Pass",
        "per_lane": []
    });
    let rendered = render_sarif_from_report_json(&input.to_string(), "1.0.0").expect("sarif");
    let parsed: Value = serde_json::from_str(&rendered).expect("valid json");
    assert_eq!(parsed["$schema"], SARIF_SCHEMA_URL);
    assert_eq!(parsed["version"], SARIF_VERSION);
    assert_eq!(parsed["runs"][0]["tool"]["driver"]["name"], "titania");
    assert_eq!(parsed["runs"][0]["tool"]["driver"]["version"], "1.0.0");
    assert_eq!(parsed["runs"][0]["results"], json!([]));
    assert_eq!(parsed["runs"][0]["invocations"][0]["executionSuccessful"], true);
}

#[test]
fn reject_report_maps_all_location_variants_and_gate_failures() {
    let input = json!({
        "variant": "Reject",
        "code_findings": [
            {
                "lane": "ast_grep",
                "rule_id": "ARCH_CORE_FS",
                "location": {
                    "Span": {
                        "file": "crates/domain/src/lib.rs",
                        "line_start": 10,
                        "col_start": 0,
                        "line_end": 10,
                        "col_end": 18
                    }
                },
                "message": "forbidden std::fs import",
                "effect": "Reject"
            },
            {
                "lane": "policy_scan",
                "rule_id": "BYPASS_CARGO_CONFIG_FLAGS",
                "location": { "Manifest": { "file": ".cargo/config.toml" } },
                "message": "unexpected rustflag",
                "effect": "Reject"
            },
            {
                "lane": "deny",
                "rule_id": "DENY_ADVISORY",
                "location": { "Dependency": { "crate_name": "foo", "version": "1.2.3" } },
                "message": "vulnerable crate",
                "effect": "Reject"
            },
            {
                "lane": "ast_grep",
                "rule_id": "FUNC_WILDCARD_IMPORT",
                "location": "Workspace",
                "message": "wildcard import",
                "effect": "Informational"
            }
        ],
        "gate_failures": [
            { "InfraFailure": { "reason": "cargo-dylint missing" } }
        ],
        "per_lane": []
    });
    let rendered = render_sarif_from_report_json(&input.to_string(), "1.0.0").expect("sarif");
    let parsed: Value = serde_json::from_str(&rendered).expect("valid json");
    let results = parsed["runs"][0]["results"].as_array().expect("results array");
    assert_eq!(results.len(), 5);
    assert_eq!(results[0]["ruleId"], "ARCH_CORE_FS");
    assert_eq!(results[0]["level"], "error");
    assert_eq!(results[0]["locations"][0]["physicalLocation"]["region"]["startLine"], 10);
    assert_eq!(results[0]["locations"][0]["physicalLocation"]["region"]["startColumn"], 1);
    assert_eq!(
        results[1]["locations"][0]["physicalLocation"]["artifactLocation"]["uri"],
        ".cargo/config.toml"
    );
    assert_eq!(results[2]["locations"][0]["logicalLocations"][0]["name"], "foo@1.2.3");
    assert_eq!(results[3]["level"], "note");
    assert_eq!(results[4]["ruleId"], "TITANIA_GATE_INFRA_FAILURE");
    assert_eq!(parsed["runs"][0]["invocations"][0]["executionSuccessful"], false);
}

#[test]
fn policy_and_input_errors_emit_sarif_diagnostics() {
    let policy = json!({
        "variant": "PolicyError",
        "diagnostics": [{ "code": "EXPIRED_EXCEPTION", "message": "expired", "path": "exceptions.toml" }]
    });
    let log = build_sarif_log(&policy, "1.0.0");
    assert_eq!(log.runs[0].results.len(), 1);
    assert_eq!(log.runs[0].results[0].rule_id, "EXPIRED_EXCEPTION");
    assert!(!log.runs[0].invocations[0].execution_successful);
}

#[test]
fn invalid_json_returns_parse_error() {
    let err = render_sarif_from_report_json("{not valid json", "1.0.0").expect_err("must fail");
    assert!(err.to_string().contains("failed to parse report JSON"));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn sarif_output_is_valid_deterministic_and_rule_complete(
        items in prop::collection::vec(
            (
                "[A-Z][A-Z0-9_]{2,16}",
                "[a-z0-9_/]{1,20}\\.rs",
                0_u32..500_u32,
                0_u32..200_u32,
                "[a-zA-Z0-9 ]{1,30}",
                any::<bool>(),
            ),
            0..12
        )
    ) {
        let findings: Vec<Value> = items
            .iter()
            .map(|(rule, file, line, col, msg, is_info)| {
                json!({
                    "rule_id": rule,
                    "location": {
                        "Span": {
                            "file": file,
                            "line_start": line,
                            "col_start": col,
                            "line_end": line,
                            "col_end": col
                        }
                    },
                    "message": msg,
                    "effect": if *is_info { "Informational" } else { "Reject" }
                })
            })
            .collect();
        let report = json!({
            "variant": if findings.is_empty() { "Pass" } else { "Reject" },
            "code_findings": findings,
            "gate_failures": [],
            "per_lane": []
        });
        let raw = report.to_string();
        let first = render_sarif_from_report_json(&raw, "1.0.0").expect("sarif 1");
        let second = render_sarif_from_report_json(&raw, "1.0.0").expect("sarif 2");
        prop_assert_eq!(&first, &second);

        let parsed: Value = serde_json::from_str(&first).expect("valid sarif json");
        prop_assert_eq!(&parsed["version"], SARIF_VERSION);
        let rules: BTreeSet<String> = parsed["runs"][0]["tool"]["driver"]["rules"]
            .as_array()
            .expect("rules")
            .iter()
            .filter_map(|r| r.get("id").and_then(Value::as_str).map(str::to_owned))
            .collect();
        for res in parsed["runs"][0]["results"].as_array().expect("results") {
            let rid = res["ruleId"].as_str().expect("ruleId");
            prop_assert!(rules.contains(rid), "missing rule descriptor for {rid}");
            let region = &res["locations"][0]["physicalLocation"]["region"];
            prop_assert!(region["startLine"].as_u64().expect("startLine") >= 1);
            prop_assert!(region["startColumn"].as_u64().expect("startColumn") >= 1);
        }
    }
}
