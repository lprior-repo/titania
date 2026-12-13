use proptest::prelude::*;
use serde_json::{Value, json};
use titania_output::{
    trends::{analyze_trend_values, render_trend_human, render_trend_markdown},
    verify_receipt::{
        ReceiptExpectations, is_valid_blake3_hex, render_verification_human, verify_receipt_value,
    },
};

fn valid_hex_strategy() -> impl Strategy<Value = String> {
    "[0-9a-f]{64}"
}

fn valid_pass_report(source: &str, policy: &str, toolchain: &str, lock: &str, ev: &str) -> Value {
    json!({
        "variant": "Pass",
        "receipt": {
            "schema_version": 1,
            "scope": "Edit",
            "source_digest": source,
            "policy_digest": policy,
            "toolchain_digest": toolchain,
            "cargo_lock_digest": lock,
            "lanes": [
                { "lane": "Fmt", "evidence_digest": ev, "clean": true },
                { "lane": "Compile", "evidence_digest": ev, "clean": true },
                { "lane": "Clippy", "evidence_digest": ev, "clean": true },
                { "lane": "AstGrep", "evidence_digest": ev, "clean": true },
                { "lane": "Dylint", "evidence_digest": ev, "clean": true },
                { "lane": "PanicScan", "evidence_digest": ev, "clean": true },
                { "lane": "PolicyScan", "evidence_digest": ev, "clean": true }
            ]
        }
    })
}

fn synthetic_report(finding_count: usize) -> Value {
    let findings: Vec<Value> = (0..finding_count)
        .map(|idx| {
            json!({
                "lane": "Clippy",
                "rule_id": if idx % 2 == 0 { "CLIPPY_UNWRAP_USED" } else { "BYPASS_ALLOW_ATTR" },
                "effect": "Reject",
                "location": {
                    "Span": {
                        "file": "src/lib.rs",
                        "line_start": idx + 1,
                        "col_start": 0,
                        "line_end": idx + 1,
                        "col_end": 5
                    }
                },
                "message": "issue"
            })
        })
        .collect();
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
    fn verify_receipt_accepts_valid_pass_and_enforces_expectations(
        source in valid_hex_strategy(),
        policy in valid_hex_strategy(),
        toolchain in valid_hex_strategy(),
        lock in valid_hex_strategy(),
        ev in valid_hex_strategy(),
    ) {
        prop_assert!(is_valid_blake3_hex(&source));
        let report = valid_pass_report(&source, &policy, &toolchain, &lock, &ev);
        let ok_exp = ReceiptExpectations {
            policy: Some(policy.clone()),
            source: Some(source.clone()),
            toolchain: Some(toolchain.clone()),
        };
        let res = verify_receipt_value(&report, &ok_exp);
        prop_assert!(res.valid);
        prop_assert_eq!(res.lane_count, 7);
        prop_assert!(render_verification_human(&res).contains("VALID"));

        let wrong_hex = if policy.starts_with('0') {
            format!("1{}", &policy[1..])
        } else {
            format!("0{}", &policy[1..])
        };
        let bad_exp = ReceiptExpectations {
            policy: Some(wrong_hex),
            source: None,
            toolchain: None,
        };
        let bad_res = verify_receipt_value(&report, &bad_exp);
        prop_assert!(!bad_res.valid);
        prop_assert!(!bad_res.issues.is_empty());
    }

    #[test]
    fn verify_receipt_rejects_any_missing_scope_lane(drop_index in 0usize..7usize) {
        let good = "a".repeat(64);
        let mut report = valid_pass_report(&good, &good, &good, &good, &good);
        let lanes = report["receipt"]["lanes"].as_array_mut().expect("lanes");
        let removed = lanes.remove(drop_index);
        let name = removed["lane"].as_str().expect("lane name").to_owned();
        let res = verify_receipt_value(&report, &ReceiptExpectations::default());
        prop_assert!(!res.valid);
        let expected = format!("receipt is missing required Edit lane `{name}`");
        prop_assert!(res.issues.contains(&expected), "issues: {:?}", res.issues);
    }

    #[test]
    fn verify_receipt_rejects_corrupted_hex_or_unclean_lane(
        bad_hex in "[g-zA-Z]{1,64}",
    ) {
        prop_assert!(!is_valid_blake3_hex(&bad_hex));
        let good = "a".repeat(64);
        let corrupted = valid_pass_report(&bad_hex, &good, &good, &good, &good);
        let res = verify_receipt_value(&corrupted, &ReceiptExpectations::default());
        prop_assert!(!res.valid);
    }

    #[test]
    fn trend_conservation_laws_hold_for_arbitrary_series(
        counts in prop::collection::vec(0usize..12usize, 1..8),
    ) {
        let inputs: Vec<(String, Value)> = counts
            .iter()
            .enumerate()
            .map(|(idx, &n)| (format!("run-{idx}.json"), synthetic_report(n)))
            .collect();
        let trend = analyze_trend_values(&inputs).expect("trend");
        prop_assert_eq!(trend.snapshot_count, counts.len());
        prop_assert_eq!(trend.first_findings, counts[0]);
        prop_assert_eq!(trend.latest_findings, *counts.last().expect("non-empty"));
        let expected_peak = counts.iter().copied().max().unwrap_or(0);
        prop_assert_eq!(trend.peak_findings, expected_peak);

        let sum_deltas: i64 = trend.points.iter().map(|p| p.delta_findings).sum();
        prop_assert_eq!(sum_deltas, trend.net_delta);

        let expected_mono = counts.windows(2).all(|w| w[1] <= w[0]);
        prop_assert_eq!(trend.is_monotonically_improving, expected_mono);

        let h1 = render_trend_human(&trend);
        let h2 = render_trend_human(&trend);
        prop_assert_eq!(h1, h2);
        let m1 = render_trend_markdown(&trend);
        let m2 = render_trend_markdown(&trend);
        prop_assert_eq!(&m1, &m2);
        prop_assert!(m1.contains("## Titania Quality Trend"));
    }
}
