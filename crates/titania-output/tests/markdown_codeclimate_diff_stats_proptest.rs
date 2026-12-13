use proptest::prelude::*;
use titania_core::{
    CommandEvidence, Digest, Finding, GateScope, Lane, LaneEvidence, LaneFailure, LaneOutcome,
    Location, PerLaneEntry, ProcessTermination, RepairHint, Report, RuleId, WorkspacePath,
};
use titania_output::{
    codeclimate::{build_codeclimate_issues, render_codeclimate_report},
    diff::{diff_report_values, render_diff_human, render_diff_markdown},
    markdown::{escape_cell, render_markdown_report},
    stats::{compute_report_stats, render_stats_human, render_stats_json},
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

fn make_reject_report(line_no: u32, col_no: u32, msg: String) -> Report {
    let path = WorkspacePath::new("src/lib.rs").expect("path");
    let loc = Location::span(path, line_no, col_no, line_no, col_no + 1).expect("span");
    let finding = Finding::reject(
        Lane::AstGrep,
        RuleId::new("BYPASS_ALLOW_ATTR").expect("rule"),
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
    fn markdown_escape_cell_strips_newlines_backticks_and_escapes_pipes(
        raw in "[a-zA-Z0-9 |`\\r\\n_:-]{0,60}",
    ) {
        let escaped = escape_cell(&raw);
        prop_assert!(!escaped.contains('\n'));
        prop_assert!(!escaped.contains('\r'));
        prop_assert!(!escaped.contains('`'));
        let stripped = escaped.replace("\\|", "");
        prop_assert!(!stripped.contains('|'));
    }

    #[test]
    fn markdown_and_codeclimate_are_deterministic_and_well_formed(
        line_no in 1_u32..400_u32,
        col_no in 0_u32..100_u32,
        msg in "[a-zA-Z0-9 _|:<>]{1,40}",
    ) {
        let report = make_reject_report(line_no, col_no, msg);
        let md_a = render_markdown_report(&report).expect("md");
        let md_b = render_markdown_report(&report).expect("md");
        prop_assert_eq!(&md_a, &md_b);
        prop_assert!(md_a.contains("## Titania Quality Gate: Reject"));
        prop_assert!(md_a.contains("### Findings (1)"));
        prop_assert!(md_a.contains("### Gate Failures (1)"));

        let cc_a = render_codeclimate_report(&report).expect("cc");
        let cc_b = render_codeclimate_report(&report).expect("cc");
        prop_assert_eq!(&cc_a, &cc_b);
        let parsed: serde_json::Value = serde_json::from_str(&cc_a).expect("valid json");
        let arr = parsed.as_array().expect("array");
        prop_assert_eq!(arr.len(), 2);
        prop_assert_eq!(arr[0]["check_name"].as_str(), Some("BYPASS_ALLOW_ATTR"));
        prop_assert_eq!(arr[0]["location"]["path"].as_str(), Some("src/lib.rs"));
        prop_assert_eq!(arr[0]["location"]["lines"]["begin"].as_u64(), Some(u64::from(line_no)));
        prop_assert_eq!(arr[1]["severity"].as_str(), Some("blocker"));

        let val = serde_json::to_value(&report).expect("val");
        let issues = build_codeclimate_issues(&val);
        prop_assert_eq!(issues.len(), 2);
        prop_assert_eq!(issues[0].fingerprint.len(), 64);
    }

    #[test]
    fn diff_report_is_reflexive_and_antisymmetric(
        line_a in 1_u32..200_u32,
        line_b in 201_u32..400_u32,
        msg_a in "[a-zA-Z0-9 ]{1,25}",
        msg_b in "[a-zA-Z0-9 ]{1,25}",
    ) {
        let rep_a = serde_json::to_value(make_reject_report(line_a, 0, msg_a)).expect("val a");
        let rep_b = serde_json::to_value(make_reject_report(line_b, 0, msg_b)).expect("val b");

        let self_diff = diff_report_values(&rep_a, &rep_a);
        prop_assert!(!self_diff.regression);
        prop_assert!(self_diff.added_findings.is_empty());
        prop_assert!(self_diff.resolved_findings.is_empty());
        prop_assert_eq!(self_diff.unchanged_findings, 1);

        let ab = diff_report_values(&rep_a, &rep_b);
        let ba = diff_report_values(&rep_b, &rep_a);
        prop_assert!(ab.regression);
        prop_assert_eq!(&ab.added_findings, &ba.resolved_findings);
        prop_assert_eq!(&ab.resolved_findings, &ba.added_findings);
        prop_assert!(render_diff_human(&ab).contains("Regression: true"));
        prop_assert!(render_diff_markdown(&ab).contains("## Titania Diff: Regression detected"));
    }

    #[test]
    fn stats_satisfy_conservation_invariants(
        line_no in 1_u32..200_u32,
        msg in "[a-zA-Z0-9 ]{1,25}",
    ) {
        let rep = serde_json::to_value(make_reject_report(line_no, 0, msg)).expect("val");
        let stats = compute_report_stats(&rep);
        prop_assert_eq!(stats.variant.as_str(), "Reject");
        prop_assert_eq!(stats.total_findings, stats.rejecting_findings + stats.informational_findings);
        let by_rule_sum: usize = stats.by_rule.values().sum();
        let by_lane_sum: usize = stats.by_lane.values().sum();
        let by_file_sum: usize = stats.by_file.values().sum();
        prop_assert_eq!(by_rule_sum, stats.total_findings);
        prop_assert_eq!(by_lane_sum, stats.total_findings);
        prop_assert_eq!(by_file_sum, stats.total_findings);
        prop_assert_eq!(stats.gate_failure_count, 1);
        let json = render_stats_json(&stats).expect("json");
        prop_assert!(json.contains("BYPASS_ALLOW_ATTR"));
        prop_assert!(render_stats_human(&stats).contains("Total findings: 1"));
    }
}
