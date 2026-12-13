use proptest::prelude::*;
use titania_aggregate::{ObligationSet, assemble_report_with_obligations};
use titania_core::{
    CommandEvidence, DiagnosticSeverity, Digest, Finding, GateScope, InputDiagnostic, Lane,
    LaneEvidence, LaneFailure, LaneOutcome, LaneReceipt, Location, PerLaneEntry, PolicyDiagnostic,
    ProcessTermination, QualityReceiptV1, ReceiptDigests, RepairHint, RuleId, SkipReason, ToolKind,
};

#[derive(Debug, Clone, Copy)]
enum SynthLane {
    Clean,
    InfoFinding,
    RejectFinding,
    Failed,
    SkippedNotApplicable,
    SkippedToolUnavailable,
    SkippedPriorCompilation,
}

fn synth_lane_strategy() -> impl Strategy<Value = SynthLane> {
    prop_oneof![
        Just(SynthLane::Clean),
        Just(SynthLane::InfoFinding),
        Just(SynthLane::RejectFinding),
        Just(SynthLane::Failed),
        Just(SynthLane::SkippedNotApplicable),
        Just(SynthLane::SkippedToolUnavailable),
        Just(SynthLane::SkippedPriorCompilation),
    ]
}

fn scope_strategy() -> impl Strategy<Value = GateScope> {
    prop_oneof![Just(GateScope::Edit), Just(GateScope::Prepush), Just(GateScope::Release)]
}

fn stub_evidence() -> LaneEvidence {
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

fn build_outcome(lane: Lane, kind: SynthLane) -> LaneOutcome {
    match kind {
        SynthLane::Clean => LaneOutcome::Clean { evidence: stub_evidence() },
        SynthLane::InfoFinding => {
            let f = Finding::informational(
                lane,
                RuleId::new("FUNC_WILDCARD_IMPORT").expect("rule"),
                Location::workspace(),
                "info".to_owned(),
                RepairHint::none(),
            );
            LaneOutcome::Findings { findings: Box::new([f]) }
        }
        SynthLane::RejectFinding => {
            let f = Finding::reject(
                lane,
                RuleId::new("BYPASS_ALLOW_ATTR").expect("rule"),
                Location::workspace(),
                "reject".to_owned(),
                RepairHint::none(),
            );
            LaneOutcome::Findings { findings: Box::new([f]) }
        }
        SynthLane::Failed => LaneOutcome::Failed {
            failure: LaneFailure::Infra { tool: "tool".to_owned(), reason: "boom".to_owned() },
        },
        SynthLane::SkippedNotApplicable => {
            LaneOutcome::Skipped { reason: SkipReason::NotApplicable }
        }
        SynthLane::SkippedToolUnavailable => {
            LaneOutcome::Skipped { reason: SkipReason::ToolUnavailable(ToolKind::CargoKani) }
        }
        SynthLane::SkippedPriorCompilation => {
            LaneOutcome::Skipped { reason: SkipReason::PriorCompilationFailure }
        }
    }
}

fn stub_receipt(scope: GateScope) -> QualityReceiptV1 {
    let d = Digest::from_bytes(b"receipt");
    let digests = ReceiptDigests::new(d.clone(), d.clone(), d.clone(), d.clone());
    let lanes: Vec<LaneReceipt> =
        scope.lanes().iter().map(|lane| LaneReceipt::new(*lane, d.clone(), true)).collect();
    QualityReceiptV1::new(scope, digests, lanes.into_boxed_slice()).expect("receipt")
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn report_verdict_is_sound_and_rejects_any_failure_or_reject_finding(
        scope in scope_strategy(),
        kinds in prop::collection::vec(synth_lane_strategy(), 12),
        require_all in any::<bool>(),
    ) {
        let lanes = scope.lanes();
        let compile_failed = lanes.iter().enumerate().any(|(idx, lane)| {
            *lane == Lane::Compile
                && matches!(kinds[idx % kinds.len()], SynthLane::RejectFinding | SynthLane::Failed)
        });
        let mut entries = Vec::with_capacity(lanes.len());
        let mut expected_reject_findings = 0usize;
        let mut expected_failed = 0usize;
        let mut expected_required_skips = 0usize;
        for (idx, lane) in lanes.iter().enumerate() {
            let kind = kinds[idx % kinds.len()];
            match kind {
                SynthLane::RejectFinding => expected_reject_findings += 1,
                SynthLane::Failed => expected_failed += 1,
                SynthLane::SkippedNotApplicable | SynthLane::SkippedToolUnavailable if require_all => {
                    expected_required_skips += 1;
                }
                SynthLane::SkippedPriorCompilation
                    if require_all && !(compile_failed && lane.depends_on_compile()) =>
                {
                    expected_required_skips += 1;
                }
                _ => {}
            }
            entries.push(PerLaneEntry::new(*lane, build_outcome(*lane, kind)));
        }

        let obligations = if require_all {
            ObligationSet::requiring(scope, lanes).expect("obligations")
        } else {
            ObligationSet::v1_legacy(scope)
        };
        let report = assemble_report_with_obligations(
            &obligations,
            entries.into_boxed_slice(),
            stub_receipt(scope),
            Box::new([]),
            Box::new([]),
        )
        .expect("assemble");

        let must_reject =
            expected_reject_findings > 0 || expected_failed > 0 || expected_required_skips > 0;
        if must_reject {
            prop_assert!(report.is_reject());
            let code_findings = report.code_findings().expect("reject code_findings");
            let gate_failures = report.gate_failures().expect("reject gate_failures");
            prop_assert_eq!(code_findings.len(), expected_reject_findings);
            prop_assert_eq!(gate_failures.len(), expected_failed + expected_required_skips);
        } else {
            prop_assert!(report.is_pass());
        }
    }

    #[test]
    fn diagnostics_precedence_input_beats_policy_beats_outcomes(
        scope in scope_strategy(),
        has_input in any::<bool>(),
        has_policy in any::<bool>(),
    ) {
        prop_assume!(has_input || has_policy);
        let input_diags: Box<[InputDiagnostic]> = if has_input {
            Box::from([InputDiagnostic::new(
                "bad input".to_owned(),
                None,
                DiagnosticSeverity::Error,
            )])
        } else {
            Box::from([])
        };
        let policy_diags: Box<[PolicyDiagnostic]> = if has_policy {
            Box::from([PolicyDiagnostic::new(
                "bad policy".to_owned(),
                None,
                DiagnosticSeverity::Error,
            )])
        } else {
            Box::from([])
        };
        let report = assemble_report_with_obligations(
            &ObligationSet::v1_legacy(scope),
            Box::new([]),
            stub_receipt(scope),
            policy_diags,
            input_diags,
        )
        .expect("assemble");

        if has_input {
            prop_assert!(report.is_input_error());
        } else {
            prop_assert!(report.is_policy_error());
        }
    }
}
