use proptest::prelude::*;
use titania_core::{
    CommandEvidence, Digest, Finding, GateScope, Lane, LaneEvidence, LaneFailure, LaneOutcome,
    Location, PerLaneEntry, ProcessTermination, RepairHint, Report, RuleId, WorkspacePath,
};
use titania_output::{
    checkstyle::render_checkstyle_report,
    csv_export::{escape_csv_field, render_csv_report},
    filter::{ReportFilter, filter_report_value},
    merge::merge_report_values,
};

fn clean_evidence() -> LaneEvidence {
    let cmd =
        CommandEvidence::new("cargo".to_owned(), Box::new(["cargo".to_owned()])).expect("cmd");
    LaneEvidence::new(
        cmd,
        "1.0.0".to_owned(),
        ProcessTermination::Exited { code: 0 },
        Digest::from_bytes(b"ok"),
    )
    .expect("evidence")
}

fn make_reject(path: &str, rule: &str, line_no: u32, msg: String) -> Report {
    let wp = WorkspacePath::new(path).expect("path");
    let loc = Location::span(wp, line_no, 0, line_no, 2).expect("span");
    let finding = Finding::reject(
        Lane::AstGrep,
        RuleId::new(rule).expect("rule"),
        loc,
        msg,
        RepairHint::none(),
    );
    let outcomes = Box::from([
        PerLaneEntry::new(Lane::Fmt, LaneOutcome::Clean { evidence: clean_evidence() }),
        PerLaneEntry::new(
            Lane::AstGrep,
            LaneOutcome::Findings { findings: Box::from([finding.clone()]) },
        ),
    ]);
    Report::reject(
        GateScope::Edit,
        Box::from([finding]),
        Box::from([LaneFailure::Infra {
            tool: "clippy".to_owned(),
            reason: "timed out".to_owned(),
        }]),
        outcomes,
    )
    .expect("reject")
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn csv_escape_quotes_commas_quotes_and_newlines(
        raw in "[a-zA-Z0-9 ,\"\\r\\n_-]{0,50}",
    ) {
        let escaped = escape_csv_field(&raw);
        let special = raw.contains([',', '"', '\n', '\r']);
        if special {
            prop_assert!(escaped.starts_with('"') && escaped.ends_with('"'));
        } else {
            prop_assert_eq!(escaped, raw);
        }
    }

    #[test]
    fn checkstyle_and_csv_render_deterministically(
        line_no in 1_u32..300_u32,
        msg in "[a-zA-Z0-9 _<>\"',-]{1,40}",
    ) {
        let report = make_reject("src/lib.rs", "BYPASS_ALLOW_ATTR", line_no, msg);
        let xml_a = render_checkstyle_report(&report).expect("xml");
        let xml_b = render_checkstyle_report(&report).expect("xml");
        prop_assert_eq!(&xml_a, &xml_b);
        prop_assert!(xml_a.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>"));
        prop_assert!(xml_a.contains("<checkstyle version=\"8.0\">"));
        prop_assert!(xml_a.contains("<file name=\"src/lib.rs\">"));
        prop_assert!(xml_a.contains("source=\"BYPASS_ALLOW_ATTR\""));
        prop_assert!(xml_a.ends_with("</checkstyle>\n"));

        let csv_a = render_csv_report(&report).expect("csv");
        let csv_b = render_csv_report(&report).expect("csv");
        prop_assert_eq!(&csv_a, &csv_b);
        prop_assert!(csv_a.starts_with("kind,lane,rule_id,effect,file,line,col,message\n"));
        prop_assert_eq!(csv_a.lines().count(), 3);
    }

    #[test]
    fn filter_is_idempotent_and_monotonic(
        line_no in 1_u32..200_u32,
        msg in "[a-zA-Z0-9 ]{1,25}",
    ) {
        let rep = serde_json::to_value(make_reject("src/lib.rs", "BYPASS_ALLOW_ATTR", line_no, msg))
            .expect("val");
        let matching = ReportFilter {
            rule: Some("BYPASS".to_owned()),
            lane: Some("AstGrep".to_owned()),
            file_prefix: Some("src/".to_owned()),
            effect: Some("Reject".to_owned()),
        };
        let once = filter_report_value(&rep, &matching);
        let twice = filter_report_value(&once, &matching);
        prop_assert_eq!(&once, &twice);
        prop_assert_eq!(once["code_findings"].as_array().map(Vec::len), Some(1));

        let non_matching = ReportFilter {
            rule: Some("FUNC_".to_owned()),
            ..ReportFilter::default()
        };
        let empty = filter_report_value(&rep, &non_matching);
        prop_assert_eq!(empty["code_findings"].as_array().map(Vec::len), Some(0));
    }

    #[test]
    fn merge_is_idempotent_and_commutative_over_findings(
        line_a in 1_u32..100_u32,
        line_b in 101_u32..200_u32,
        msg_a in "[a-zA-Z0-9 ]{1,20}",
        msg_b in "[a-zA-Z0-9 ]{1,20}",
    ) {
        let rep_a = serde_json::to_value(make_reject("src/a.rs", "BYPASS_ALLOW_ATTR", line_a, msg_a))
            .expect("val a");
        let rep_b = serde_json::to_value(make_reject("src/b.rs", "BYPASS_UNSAFE_CODE", line_b, msg_b))
            .expect("val b");

        let dup = merge_report_values(&[rep_a.clone(), rep_a.clone()]).expect("merge dup");
        prop_assert_eq!(dup["code_findings"].as_array().map(Vec::len), Some(1));
        prop_assert_eq!(dup["merged_report_count"].as_u64(), Some(2));

        let ab = merge_report_values(&[rep_a.clone(), rep_b.clone()]).expect("merge ab");
        let ba = merge_report_values(&[rep_b, rep_a]).expect("merge ba");
        prop_assert_eq!(&ab["code_findings"], &ba["code_findings"]);
        prop_assert_eq!(ab["code_findings"].as_array().map(Vec::len), Some(2));
        prop_assert_eq!(ab["variant"].as_str(), Some("Reject"));
    }
}

#[test]
fn merge_respects_variant_precedence_lattice() {
    let pass = serde_json::json!({"variant":"Pass","scope":"Edit","code_findings":[],"gate_failures":[],"per_lane":[]});
    let reject = serde_json::json!({"variant":"Reject","scope":"Edit","code_findings":[],"gate_failures":[],"per_lane":[]});
    let policy = serde_json::json!({"variant":"PolicyError","diagnostics":[]});
    let input = serde_json::json!({"variant":"InputError","diagnostics":[]});

    assert_eq!(
        merge_report_values(&[pass.clone(), reject.clone()]).expect("m")["variant"],
        "Reject"
    );
    assert_eq!(
        merge_report_values(&[reject.clone(), policy.clone()]).expect("m")["variant"],
        "PolicyError"
    );
    assert_eq!(
        merge_report_values(&[policy, input, pass, reject]).expect("m")["variant"],
        "InputError"
    );
}
