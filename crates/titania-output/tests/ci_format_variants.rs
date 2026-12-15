use serde_json::{Value, json};
use titania_output::{checkstyle::render_checkstyle_value, codeclimate::build_codeclimate_issues};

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
