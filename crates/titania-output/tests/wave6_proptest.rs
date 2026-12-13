use proptest::prelude::*;
use serde_json::{Value, json};
use titania_output::{
    baseline::{
        BaselineError, check_value_against_baseline, create_baseline_from_value,
        parse_and_verify_baseline, ratchet_baseline_from_value, render_baseline_json,
    },
    html_report::{escape_html, render_html_value},
};

fn finding_strategy() -> impl Strategy<Value = Value> {
    (
        prop_oneof![Just("AstGrep"), Just("Clippy"), Just("Dylint"), Just("PolicyScan")],
        prop_oneof![
            Just("BYPASS_ALLOW_ATTR"),
            Just("CLIPPY_UNWRAP_USED"),
            Just("PANIC_EXPLICIT"),
            Just("BYPASS_UNSAFE_CODE"),
        ],
        "[a-z]{1,6}/[a-z]{1,6}\\.rs",
        1u64..300u64,
        "[a-zA-Z0-9 <>&\"'_\\-]{1,32}",
    )
        .prop_map(|(lane, rule, file, line, msg)| {
            json!({
                "lane": lane,
                "rule_id": rule,
                "effect": "Reject",
                "location": {
                    "Span": {
                        "file": file,
                        "line_start": line,
                        "col_start": 0,
                        "line_end": line,
                        "col_end": 5
                    }
                },
                "message": msg
            })
        })
}

fn report_from_findings(findings: Vec<Value>) -> Value {
    let variant = if findings.is_empty() { "Pass" } else { "Reject" };
    json!({
        "variant": variant,
        "scope": "Edit",
        "code_findings": findings,
        "gate_failures": [],
        "per_lane": []
    })
}

proptest! {
    #[test]
    fn baseline_self_check_has_zero_new_and_zero_stale(
        findings in prop::collection::vec(finding_strategy(), 0..10),
    ) {
        let report = report_from_findings(findings);
        let baseline = create_baseline_from_value(&report);
        let raw = render_baseline_json(&baseline).expect("serialize baseline");
        let verified = parse_and_verify_baseline(&raw).expect("verify baseline");
        prop_assert_eq!(&verified, &baseline);

        let checked = check_value_against_baseline(&verified, &report);
        prop_assert_eq!(checked.summary.new_count, 0);
        prop_assert_eq!(checked.summary.stale_count, 0);
        prop_assert_eq!(checked.filtered_report["variant"].as_str(), Some("Pass"));
    }

    #[test]
    fn baseline_ratchet_is_monotonic_and_idempotent(
        initial in prop::collection::vec(finding_strategy(), 0..8),
        current in prop::collection::vec(finding_strategy(), 0..8),
    ) {
        let r_init = report_from_findings(initial);
        let r_curr = report_from_findings(current);
        let baseline = create_baseline_from_value(&r_init);

        let once = ratchet_baseline_from_value(&baseline, &r_curr);
        prop_assert!(once.kept_count <= baseline.entries.len());
        prop_assert_eq!(once.kept_count + once.removed_count, baseline.entries.len());
        prop_assert_eq!(once.baseline.total, once.kept_count);

        let twice = ratchet_baseline_from_value(&once.baseline, &r_curr);
        prop_assert_eq!(&twice.baseline, &once.baseline);
        prop_assert_eq!(twice.removed_count, 0);

        let raw = render_baseline_json(&once.baseline).expect("serialize ratcheted");
        prop_assert!(parse_and_verify_baseline(&raw).is_ok());
    }

    #[test]
    fn baseline_digest_tampering_is_always_rejected(
        findings in prop::collection::vec(finding_strategy(), 1..6),
    ) {
        let report = report_from_findings(findings);
        let mut baseline = create_baseline_from_value(&report);
        baseline.digest = "0".repeat(64);
        let raw = render_baseline_json(&baseline).expect("serialize tampered");
        let err = parse_and_verify_baseline(&raw).expect_err("tampered digest must fail");
        let is_mismatch = matches!(err, BaselineError::DigestMismatch { .. });
        prop_assert!(is_mismatch);
    }

    #[test]
    fn html_escape_eliminates_all_raw_html_specials(raw in "[a-zA-Z0-9 <>&\"'/\n]{0,80}") {
        let escaped = escape_html(&raw);
        prop_assert!(!escaped.contains('<'));
        prop_assert!(!escaped.contains('>'));
        prop_assert!(!escaped.contains('"'));
        prop_assert!(!escaped.contains('\''));
    }

    #[test]
    fn html_report_is_deterministic_and_escapes_script_payloads(
        findings in prop::collection::vec(finding_strategy(), 0..6),
    ) {
        let mut all = findings;
        all.push(json!({
            "lane": "AstGrep",
            "rule_id": "BYPASS_ALLOW_ATTR",
            "effect": "Reject",
            "location": {
                "Span": {
                    "file": "src/<script>alert(1)</script>.rs",
                    "line_start": 1,
                    "col_start": 0,
                    "line_end": 1,
                    "col_end": 2
                }
            },
            "message": "<img src=x onerror=alert(1)>"
        }));
        let report = report_from_findings(all);
        let h1 = render_html_value(&report);
        let h2 = render_html_value(&report);
        prop_assert_eq!(&h1, &h2);
        prop_assert!(h1.starts_with("<!DOCTYPE html>"));
        prop_assert!(!h1.contains("<script>"));
        prop_assert!(!h1.contains("<img "));
        prop_assert!(h1.contains("&lt;script&gt;"));
    }
}
