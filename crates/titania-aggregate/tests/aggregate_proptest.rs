use proptest::prelude::*;
use titania_aggregate::{
    ObligationSet, assemble_report, compute_evidence_digest, read_lane_artifacts,
};
use titania_core::{
    CommandEvidence, DiagnosticSeverity, Digest, Finding, GateScope, InputDiagnostic, Lane,
    LaneEvidence, LaneOutcome, LaneReceipt, Location, PerLaneEntry, PolicyDiagnostic,
    ProcessTermination, QualityReceiptV1, ReceiptDigests, RepairHint, RuleId, TextRange,
    WorkspacePath,
};

fn clean_evidence() -> LaneEvidence {
    let cmd = CommandEvidence::new(
        "cargo".into(),
        vec!["cargo".to_owned(), "check".to_owned()].into_boxed_slice(),
    )
    .expect("cmd");
    LaneEvidence::new(
        cmd,
        "1.0.0".into(),
        ProcessTermination::Exited { code: 0 },
        Digest::from_bytes(b"ev"),
    )
    .expect("evidence")
}

fn dummy_receipt(scope: GateScope) -> QualityReceiptV1 {
    let digests = ReceiptDigests::new(
        Digest::from_bytes(&[1u8; 32]),
        Digest::from_bytes(&[2u8; 32]),
        Digest::from_bytes(&[3u8; 32]),
        Digest::from_bytes(&[4u8; 32]),
    );
    let lanes: Box<[LaneReceipt]> = scope
        .lanes()
        .iter()
        .map(|&lane| LaneReceipt::new(lane, Digest::from_bytes(b"ev"), true))
        .collect();
    QualityReceiptV1::new(scope, digests, lanes).expect("valid receipt")
}

fn pass_entries(scope: GateScope) -> Box<[PerLaneEntry]> {
    scope
        .lanes()
        .iter()
        .map(|&lane| PerLaneEntry::new(lane, LaneOutcome::Clean { evidence: clean_evidence() }))
        .collect()
}

fn scope_strategy() -> impl Strategy<Value = GateScope> {
    prop_oneof![Just(GateScope::Edit), Just(GateScope::Prepush), Just(GateScope::Release)]
}

proptest! {
    #[test]
    fn input_diagnostics_always_dominate_policy_and_lane_findings(
        scope in scope_strategy(),
        msg in "[a-zA-Z0-9 _-]{1,40}",
    ) {
        let receipt = dummy_receipt(scope);
        let outcomes = pass_entries(scope);
        let policy_diags = vec![PolicyDiagnostic::new(
            "policy err".to_owned(),
            None,
            DiagnosticSeverity::Error,
        )]
        .into_boxed_slice();
        let input_diags =
            vec![InputDiagnostic::new(msg, None, DiagnosticSeverity::Error)].into_boxed_slice();
        let report = assemble_report(scope, outcomes, receipt, policy_diags, input_diags)
            .expect("assemble input error");
        let val = serde_json::to_value(&report).expect("ser");
        prop_assert_eq!(val["variant"].as_str(), Some("InputError"));
    }

    #[test]
    fn policy_diagnostics_always_dominate_clean_or_reject_lanes(
        scope in scope_strategy(),
        msg in "[a-zA-Z0-9 _-]{1,40}",
    ) {
        let receipt = dummy_receipt(scope);
        let outcomes = pass_entries(scope);
        let policy_diags =
            vec![PolicyDiagnostic::new(msg, None, DiagnosticSeverity::Error)].into_boxed_slice();
        let report = assemble_report(scope, outcomes, receipt, policy_diags, Box::new([]))
            .expect("assemble policy error");
        let val = serde_json::to_value(&report).expect("ser");
        prop_assert_eq!(val["variant"].as_str(), Some("PolicyError"));
    }

    #[test]
    fn any_reject_finding_produces_reject_report(
        scope in scope_strategy(),
        line in 1u32..500u32,
        msg in "[a-zA-Z0-9 _-]{1,32}",
    ) {
        let receipt = dummy_receipt(scope);
        let mut entries: Vec<PerLaneEntry> = pass_entries(scope).into_vec();
        let loc = Location::span(WorkspacePath::new("src/lib.rs").expect("path"), line, 0, line, 4)
            .expect("span");
        let hint = RepairHint::patch("src/lib.rs".into(), TextRange::new(0, 4).expect("range"), "ok".into());
        let finding = Finding::reject(
            Lane::Fmt,
            RuleId::new("BYPASS_ALLOW_ATTR").expect("rule"),
            loc,
            msg,
            hint,
        );
        if let Some(first) = entries.first_mut() {
            *first = PerLaneEntry::new(
                Lane::Fmt,
                LaneOutcome::Findings { findings: Box::from([finding]) },
            );
        }
        let report = assemble_report(
            scope,
            entries.into_boxed_slice(),
            receipt,
            Box::new([]),
            Box::new([]),
        )
        .expect("assemble reject");
        let val = serde_json::to_value(&report).expect("ser");
        prop_assert_eq!(val["variant"].as_str(), Some("Reject"));
    }

    #[test]
    fn evidence_digest_is_deterministic_and_rejects_nonzero_exit(
        exit_code in -128i32..128i32,
        ver in "[0-9]\\.[0-9]\\.[0-9]",
        payload in prop::collection::vec(any::<u8>(), 0..64),
    ) {
        let cmd = CommandEvidence::new(
            "cargo".into(),
            vec!["cargo".to_owned(), "clippy".to_owned()].into_boxed_slice(),
        )
        .expect("cmd");
        let res = LaneEvidence::new(
            cmd.clone(),
            ver.clone(),
            ProcessTermination::Exited { code: exit_code },
            Digest::from_bytes(&payload),
        );
        if exit_code != 0 {
            prop_assert!(res.is_err());
        } else {
            let ev = res.expect("zero exit evidence");
            let d1 = compute_evidence_digest(&ev).expect("digest 1");
            let d2 = compute_evidence_digest(&ev).expect("digest 2");
            prop_assert_eq!(&d1, &d2);
            prop_assert_eq!(d1.as_hex().len(), 64);
            prop_assert!(d1.as_hex().chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        }
    }

    #[test]
    fn obligation_set_scope_matches_and_empty_dir_reports_missing_artifacts(
        scope in scope_strategy(),
    ) {
        let obligations = ObligationSet::v1_legacy(scope);
        prop_assert_eq!(obligations.scope(), scope);
        let tmp = tempfile::tempdir().expect("tempdir");
        let entries = read_lane_artifacts(tmp.path(), scope).expect("read missing as infra");
        prop_assert_eq!(entries.len(), scope.lanes().len());
    }
}
