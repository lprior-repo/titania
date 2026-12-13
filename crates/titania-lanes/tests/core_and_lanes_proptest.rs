use proptest::prelude::*;
use titania_core::{
    CommandEvidence, Digest, Finding, GateScope, Lane, LaneEvidence, LaneOutcome, Location,
    PerLaneEntry, ProcessTermination, RepairHint, Report, RuleId, WorkspacePath,
};

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    #[test]
    fn rule_id_accepts_valid_uppercase_and_rejects_lowercase(
        head in "[A-Z]{2,8}",
        tail in "[A-Z0-9_]{1,16}",
        bad in "[a-z]{1,8}",
    ) {
        let valid = format!("{head}_{tail}");
        let parsed = RuleId::new(&valid).expect("valid rule id");
        prop_assert_eq!(parsed.as_str(), valid.as_str());
        prop_assert!(RuleId::new(&bad).is_err());
    }

    #[test]
    fn workspace_path_rejects_absolute_and_parent_traversal(
        seg in "[a-z0-9_-]{1,12}",
    ) {
        let rel = format!("src/{seg}.rs");
        let wp = WorkspacePath::new(&rel).expect("relative path");
        prop_assert_eq!(wp.as_str(), rel.as_str());
        let abs = format!("/{seg}.rs");
        prop_assert!(WorkspacePath::new(&abs).is_err());
        let rel = format!("../{seg}.rs");
        prop_assert!(WorkspacePath::new(&rel).is_err());
    }

    #[test]
    fn digest_is_deterministic_64_char_lowercase_hex(
        payload in prop::collection::vec(any::<u8>(), 0..256),
    ) {
        let a = Digest::from_bytes(&payload);
        let b = Digest::from_bytes(&payload);
        prop_assert_eq!(&a, &b);
        prop_assert_eq!(a.as_hex().len(), 64);
        prop_assert!(a.as_hex().chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    }

    #[test]
    fn report_json_round_trip_preserves_findings_and_lanes(
        line_no in 1_u32..500_u32,
        msg in "[a-zA-Z0-9 _.:-]{1,40}",
    ) {
        let cmd = CommandEvidence::new("cargo".to_owned(), Box::new(["cargo".to_owned()])).expect("cmd");
        let ev = LaneEvidence::new(
            cmd,
            "1.0.0".to_owned(),
            ProcessTermination::Exited { code: 0 },
            Digest::from_bytes(b"clean"),
        )
        .expect("ev");
        let loc = Location::span(
            WorkspacePath::new("src/lib.rs").expect("wp"),
            line_no,
            0,
            line_no,
            5,
        )
        .expect("loc");
        let finding = Finding::reject(
            Lane::Clippy,
            RuleId::new("CLIPPY_UNWRAP_USED").expect("rule"),
            loc,
            msg.clone(),
            RepairHint::none(),
        );
        let report = Report::reject(
            GateScope::Edit,
            Box::from([finding.clone()]),
            Box::new([]),
            Box::from([
                PerLaneEntry::new(Lane::Fmt, LaneOutcome::Clean { evidence: ev }),
                PerLaneEntry::new(Lane::Clippy, LaneOutcome::Findings { findings: Box::from([finding]) }),
            ]),
        )
        .expect("report");
        let json = serde_json::to_string(&report).expect("serialize");
        let decoded: serde_json::Value = serde_json::from_str(&json).expect("deserialize");
        prop_assert_eq!(decoded["variant"].as_str(), Some("Reject"));
        prop_assert_eq!(decoded["code_findings"][0]["message"].as_str(), Some(msg.as_str()));
        prop_assert_eq!(decoded["per_lane"].as_array().map(Vec::len), Some(2));
    }
}
