use serde_json::{Value, json};
use titania_output::{
    OutputComponent,
    catalog_list::{RuleListFilter, build_catalog_listing},
    checkstyle::render_checkstyle_value,
    codeclimate::build_codeclimate_issues,
    csv_export::render_csv_value,
    github::render_github_value,
    html_report::render_html_value,
    junit::escape_xml,
    sarif::build_sarif_log,
    stats::compute_report_stats,
    verify_receipt::{ReceiptExpectations, verify_receipt_value},
};

fn diagnostic_report(variant: &str) -> Value {
    json!({
        "variant": variant,
        "diagnostics": [{ "message": "policy file is unreadable", "file": "titania.toml" }]
    })
}

fn informational_reject() -> Value {
    json!({
        "variant": "Reject",
        "code_findings": [{
            "rule_id": "CLIPPY_TODO",
            "message": "note only",
            "effect": "Informational",
            "location": { "File": { "file": "src/lib.rs" } }
        }],
        "gate_failures": []
    })
}

#[test]
fn codeclimate_reports_policy_and_input_diagnostics() {
    let policy = build_codeclimate_issues(&diagnostic_report("PolicyError"));
    assert_eq!(policy.len(), 1);
    assert_eq!(policy[0].check_name, "TITANIA_POLICY_ERROR");
    let input = build_codeclimate_issues(&diagnostic_report("InputError"));
    assert_eq!(input.len(), 1);
    assert_eq!(input[0].check_name, "TITANIA_INPUT_ERROR");
}

#[test]
fn codeclimate_marks_informational_findings_as_info() {
    let issues = build_codeclimate_issues(&informational_reject());
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].severity, "info");
}

#[test]
fn checkstyle_reports_policy_and_input_diagnostics() {
    let policy = render_checkstyle_value(&diagnostic_report("PolicyError"));
    assert!(policy.contains("TITANIA_POLICY_ERROR"), "{policy}");
    let input = render_checkstyle_value(&diagnostic_report("InputError"));
    assert!(input.contains("TITANIA_INPUT_ERROR"), "{input}");
}

#[test]
fn checkstyle_marks_informational_findings_as_info() {
    let rendered = render_checkstyle_value(&informational_reject());
    assert!(rendered.contains("severity=\"info\""), "{rendered}");
}

#[test]
fn csv_lists_policy_and_input_diagnostics() {
    let policy = render_csv_value(&diagnostic_report("PolicyError"));
    assert!(policy.contains("policy_error"), "{policy}");
    let input = render_csv_value(&diagnostic_report("InputError"));
    assert!(input.contains("input_error"), "{input}");
}

#[test]
fn github_marks_informational_findings_as_notices() {
    let rendered = render_github_value(&informational_reject());
    assert!(rendered.starts_with("::notice"), "{rendered}");
}

#[test]
fn junit_escapes_ampersands() {
    assert_eq!(escape_xml("a&b<c"), "a&amp;b&lt;c");
}

#[test]
fn stats_count_informational_findings_apart_from_rejecting_ones() {
    let stats = compute_report_stats(&informational_reject());
    assert_eq!(stats.total_findings, 1);
    assert_eq!(stats.informational_findings, 1);
    assert_eq!(stats.rejecting_findings, 0);
}

#[test]
fn sarif_rule_levels_follow_the_catalog_effect() {
    let report = json!({
        "variant": "Reject",
        "code_findings": [
            {
                "rule_id": "FUNC_WILDCARD_IMPORT",
                "message": "wildcard import",
                "effect": "Reject",
                "location": { "File": { "file": "src/lib.rs" } }
            },
            {
                "rule_id": "FUNC_UNWRAP_OR",
                "message": "unwrap_or",
                "effect": "Informational",
                "location": { "File": { "file": "src/lib.rs" } }
            }
        ],
        "gate_failures": []
    });
    let log = build_sarif_log(&report, "1.0.0");
    let rules = &log.runs[0].tool.driver.rules;
    let level_of = |id: &str| {
        rules
            .iter()
            .find(|rule| rule.id == id)
            .map(|rule| rule.default_configuration.level.clone())
            .expect("rule descriptor present")
    };
    assert_eq!(level_of("FUNC_WILDCARD_IMPORT"), "note");
    assert_eq!(level_of("FUNC_UNWRAP_OR"), "error");
}

#[test]
fn verify_receipt_knows_the_release_scope() {
    let report = json!({
        "variant": "Pass",
        "receipt": { "schema_version": 1, "scope": "Release", "lanes": [] }
    });
    let result = verify_receipt_value(&report, &ReceiptExpectations::default());
    assert!(
        result.issues.iter().all(|issue| !issue.contains("not a known gate scope")),
        "{:?}",
        result.issues
    );
    assert!(
        result.issues.iter().any(|issue| issue.contains("missing required Release lane")),
        "{:?}",
        result.issues
    );
}

#[test]
fn catalog_source_filter_matches_one_part_of_a_combined_source() {
    let filter = RuleListFilter { prefix: None, source: Some(String::from("dylint")) };
    let listing = build_catalog_listing(&filter);
    assert!(
        listing.rules.iter().any(|rule| rule.rule_id == "BOUNDED_EXECUTION_UNBOUNDED_LOOP"),
        "a rule sourced from ast-grep+dylint must match the dylint filter"
    );
}

#[test]
fn output_components_have_stable_names() {
    let expected = [
        (OutputComponent::Baseline, "baseline"),
        (OutputComponent::CatalogList, "catalog-list"),
        (OutputComponent::CsvExport, "csv"),
        (OutputComponent::HtmlReport, "html"),
        (OutputComponent::VerifyReceipt, "verify-receipt"),
    ];
    for (component, name) in expected {
        assert_eq!(component.as_str(), name);
    }
}

#[test]
fn html_marks_a_pass_with_the_pass_badge() {
    let rendered = render_html_value(&json!({ "variant": "Pass" }));
    assert!(rendered.contains("<span class=\"badge pass\">Pass</span>"), "{rendered}");
}

#[test]
fn html_marks_each_failing_variant_with_the_reject_badge() {
    for variant in ["Reject", "PolicyError", "InputError"] {
        let rendered = render_html_value(&json!({ "variant": variant }));
        let badge = format!("<span class=\"badge reject\">{variant}</span>");
        assert!(rendered.contains(&badge), "{rendered}");
    }
}

#[test]
fn verify_receipt_names_lanes_outside_the_scope() {
    let report = json!({
        "variant": "Pass",
        "receipt": { "schema_version": 1, "scope": "Edit", "lanes": [{ "lane": "Bogus" }] }
    });
    let result = verify_receipt_value(&report, &ReceiptExpectations::default());
    assert!(
        result
            .issues
            .iter()
            .any(|issue| issue == "receipt lane `Bogus` is not part of the Edit gate"),
        "{:?}",
        result.issues
    );
}

#[test]
fn verify_receipt_knows_the_prepush_scope() {
    let report = json!({
        "variant": "Pass",
        "receipt": { "schema_version": 1, "scope": "Prepush", "lanes": [] }
    });
    let result = verify_receipt_value(&report, &ReceiptExpectations::default());
    assert!(
        result.issues.iter().all(|issue| !issue.contains("not a known gate scope")),
        "{:?}",
        result.issues
    );
    assert!(
        result.issues.iter().any(|issue| issue.contains("missing required Prepush lane")),
        "{:?}",
        result.issues
    );
}

#[test]
fn sarif_reports_policy_and_input_diagnostics() {
    for (variant, rule) in
        [("PolicyError", "TITANIA_POLICY_ERROR"), ("InputError", "TITANIA_INPUT_ERROR")]
    {
        let log = build_sarif_log(&diagnostic_report(variant), "1.0.0");
        let results = &log.runs[0].results;
        assert!(results.iter().any(|result| result.rule_id == rule), "{variant}");
    }
}
