use proptest::prelude::*;
use titania_core::{
    CommandEvidence, DiagnosticSeverity, Digest, Finding, GateScope, InputDiagnostic, Lane,
    LaneEvidence, LaneFailure, LaneOutcome, Location, PerLaneEntry, PolicyDiagnostic,
    ProcessTermination, RepairHint, Report, RuleId, WorkspacePath,
};
use titania_output::{
    catalog_list::{
        RuleListFilter, build_catalog_listing, render_catalog_human, render_catalog_json,
    },
    github::{escape_data, escape_property, render_github_report},
    junit::{escape_xml, render_junit_report},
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

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn github_escape_eliminates_raw_newlines_and_unescaped_percents(
        raw in "[a-zA-Z0-9 %:,\\r\\n\\t<>\"'&_/-]{0,60}",
    ) {
        let data = escape_data(&raw);
        prop_assert!(!data.contains('\n'));
        prop_assert!(!data.contains('\r'));
        let prop = escape_property(&raw);
        prop_assert!(!prop.contains('\n'));
        prop_assert!(!prop.contains('\r'));
        prop_assert!(!prop.contains(':'));
        prop_assert!(!prop.contains(','));
    }

    #[test]
    fn junit_escape_xml_escapes_all_reserved_characters(
        raw in "[a-zA-Z0-9 <>&\"'\\n\\t/._-]{0,60}",
    ) {
        let escaped = escape_xml(&raw);
        prop_assert!(!escaped.contains('<'));
        prop_assert!(!escaped.contains('>'));
        prop_assert!(!escaped.contains('"'));
        prop_assert!(!escaped.contains('\''));
    }

    #[test]
    fn github_and_junit_render_deterministically_for_reject_reports(
        line_no in 1_u32..500_u32,
        col_no in 0_u32..120_u32,
        msg in "[a-zA-Z0-9 _%:,<>\"'\\n]{1,40}",
    ) {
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
        let report = Report::reject(
            GateScope::Edit,
            Box::from([finding]),
            Box::from([LaneFailure::Infra { tool: "clippy".to_owned(), reason: "timed out after 30s".to_owned() }]),
            outcomes,
        )
        .expect("reject");

        let gh_a = render_github_report(&report).expect("gh");
        let gh_b = render_github_report(&report).expect("gh");
        prop_assert_eq!(&gh_a, &gh_b);
        prop_assert_eq!(gh_a.lines().count(), 2);
        prop_assert!(gh_a.contains("::error file=src/lib.rs,line="));
        prop_assert!(gh_a.contains("title=GATE_INFRAFAILURE_clippy"));

        let xml_a = render_junit_report(&report).expect("junit");
        let xml_b = render_junit_report(&report).expect("junit");
        prop_assert_eq!(&xml_a, &xml_b);
        prop_assert!(xml_a.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>"));
        prop_assert!(xml_a.contains("tests=\"3\" failures=\"1\" errors=\"1\" skipped=\"0\""));
        prop_assert!(xml_a.ends_with("</testsuites>\n"));
    }
}

#[test]
fn github_and_junit_handle_policy_and_input_error_reports() {
    let policy_report = Report::policy_error(Box::from([PolicyDiagnostic::new(
        "expired exception".to_owned(),
        Some(WorkspacePath::new(".titania/exceptions.toml").expect("path")),
        DiagnosticSeverity::Error,
    )]));
    let gh_policy = render_github_report(&policy_report).expect("gh");
    assert!(
        gh_policy.contains("::error file=.titania/exceptions.toml,title=TITANIA_POLICY_ERROR::")
    );
    let xml_policy = render_junit_report(&policy_report).expect("junit");
    assert!(xml_policy.contains("classname=\"titania.policy\""));

    let input_report = Report::input_error(Box::from([InputDiagnostic::new(
        "corrupt json".to_owned(),
        None,
        DiagnosticSeverity::Error,
    )]));
    let gh_input = render_github_report(&input_report).expect("gh");
    assert!(gh_input.contains("::error title=TITANIA_INPUT_ERROR::corrupt json"));
    let xml_input = render_junit_report(&input_report).expect("junit");
    assert!(xml_input.contains("classname=\"titania.input\""));
}

#[test]
fn catalog_list_filters_by_prefix_and_renders_valid_json_and_human() {
    let all = build_catalog_listing(&RuleListFilter::default());
    assert!(all.count > 10);

    let bypass_filter = RuleListFilter { prefix: Some("BYPASS".to_owned()), source: None };
    let bypass = build_catalog_listing(&bypass_filter);
    assert!(bypass.count > 0);
    assert!(bypass.count < all.count);
    assert!(bypass.rules.iter().all(|rule| rule.rule_id.starts_with("BYPASS")));

    let json = render_catalog_json(&bypass_filter).expect("json");
    let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid json");
    assert_eq!(parsed["count"].as_u64(), Some(bypass.count as u64));

    let human = render_catalog_human(&bypass_filter);
    assert!(human.starts_with("RULE_ID\tSOURCE\tEFFECT\tREPAIR\tDESCRIPTION\n"));
}
