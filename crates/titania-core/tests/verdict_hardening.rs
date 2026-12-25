use titania_core::{
    Digest, Finding, GateScope, Lane, LaneFailure, LaneOutcome, LaneReceipt, Location,
    ManifestStatus, PerLaneEntry, QualityReceipt, ReceiptDigests, RepairHint, Report, ReportError,
    RuleId, SkipReason, WorkspacePath, WorkspacePathError, classify_manifest,
};

fn receipt(lanes: &[Lane], clean: bool) -> QualityReceipt {
    let digest = Digest::from_bytes(b"evidence");
    let lanes = lanes.iter().map(|lane| LaneReceipt::new(*lane, digest.clone(), clean)).collect();
    QualityReceipt::new(
        GateScope::Edit,
        ReceiptDigests::new(digest.clone(), digest.clone(), digest.clone(), digest),
        lanes,
    )
    .expect("receipt")
}

fn skipped_lanes() -> Box<[PerLaneEntry]> {
    let skipped = LaneOutcome::Skipped { reason: SkipReason::NotApplicable };
    GateScope::Edit.lanes().iter().map(|lane| PerLaneEntry::new(*lane, skipped.clone())).collect()
}

fn advisory() -> Finding {
    Finding::informational(
        Lane::Clippy,
        RuleId::new("TEST_STYLE_NOTE").expect("rule"),
        Location::workspace(),
        "style note".to_owned(),
        RepairHint::none(),
    )
}

#[test]
fn a_findings_outcome_without_findings_does_not_pass() {
    assert!(!LaneOutcome::Findings { findings: Box::new([]) }.is_pass());
    assert!(LaneOutcome::Findings { findings: Box::new([advisory()]) }.is_pass());
}

#[test]
fn a_pass_report_needs_a_clean_receipt_for_every_lane_it_lists() {
    let lanes = GateScope::Edit.lanes();
    let mut duplicated = lanes.to_vec();
    duplicated[1] = duplicated[0];
    for bad in [receipt(lanes, false), receipt(&lanes[1..], true), receipt(&duplicated, true)] {
        let message = Report::pass(bad, skipped_lanes()).expect_err("must refuse").to_string();
        assert_eq!(
            message,
            "pass receipt must list exactly the per_lane lanes, in order and each marked clean"
        );
    }
    assert!(Report::pass(receipt(lanes, true), skipped_lanes()).is_ok());
}

#[test]
fn a_pass_report_with_an_unclean_receipt_lane_does_not_load() {
    let good = Report::pass(receipt(GateScope::Edit.lanes(), true), skipped_lanes()).expect("pass");
    let mut value = serde_json::to_value(&good).expect("json");
    assert!(serde_json::from_value::<Report>(value.clone()).is_ok());
    value["receipt"]["lanes"][2]["clean"] = serde_json::Value::Bool(false);
    assert!(serde_json::from_value::<Report>(value).is_err());
}

#[test]
fn a_reject_report_needs_a_rejecting_finding_or_a_gate_failure() {
    let reject = |failures: Box<[LaneFailure]>| {
        Report::reject(GateScope::Edit, Box::new([advisory()]), failures, Box::new([]))
    };
    assert_eq!(reject(Box::new([])), Err(ReportError::EmptyReject));
    let failure = LaneFailure::Infra { tool: "cargo".to_owned(), reason: "gone".to_owned() };
    assert!(reject(Box::new([failure])).is_ok());
}

#[test]
fn workspace_paths_have_one_spelling() {
    let spelled = |raw: &str| WorkspacePath::new(raw).expect("valid").as_str().to_owned();
    for raw in ["./src/lib.rs", "src//lib.rs", "src/./lib.rs", "src/lib.rs/", ".//src/lib.rs"] {
        assert_eq!(spelled(raw), "src/lib.rs", "{raw}");
    }
    assert_eq!(spelled("crates/*-core/src"), "crates/*-core/src");
    assert_eq!(spelled(".cargo/config.toml"), ".cargo/config.toml");
    assert_eq!(spelled("."), ".");
    assert_eq!(spelled("./"), ".");
}

#[test]
fn workspace_paths_refuse_characters_that_hide_or_reorder_text() {
    assert_eq!(WorkspacePath::new("a\u{7f}b"), Err(WorkspacePathError::ControlByte(0x7f)));
    assert_eq!(WorkspacePath::new("a\u{85}b"), Err(WorkspacePathError::ControlByte(0x85)));
    for hidden in ['\u{202e}', '\u{2066}', '\u{200b}', '\u{200f}', '\u{feff}', '\u{2028}'] {
        let error = WorkspacePath::new(&format!("src/{hidden}lib.rs")).expect_err("must refuse");
        assert_eq!(
            error.to_string(),
            format!(
                "workspace path must not contain invisible or text-reordering characters; found {hidden:?}"
            )
        );
    }
    for honest in ["src/über.rs", "docs/日本語.md", "docs/\u{645}\u{6cc}\u{200c}\u{62e}.md"] {
        assert_eq!(WorkspacePath::new(honest).expect("valid").as_str(), honest);
    }
}

#[test]
fn workspace_paths_are_checked_after_normalization() {
    assert_eq!(
        WorkspacePath::new("\u{212a}:/src/lib.rs"),
        Err(WorkspacePathError::DriveAbsolute("K:".to_owned()))
    );
}

#[test]
fn a_patch_hint_must_stay_inside_the_workspace_when_it_is_read() {
    let hint = |file: &str| {
        serde_json::from_value::<RepairHint>(serde_json::json!({
            "Patch": { "file": file, "range": { "start_byte": 0, "end_byte": 1 }, "replacement": "" }
        }))
    };
    assert!(hint("src/lib.rs").is_ok());
    for outside in ["/etc/passwd", "../other/src/lib.rs", "src/\0.rs", ""] {
        assert!(hint(outside).is_err(), "{outside:?}");
    }
}

#[test]
fn inline_and_dotted_manifest_tables_count_as_tables() {
    let workspace = ["workspace = { members = [] }\n", "workspace.members = []\n"];
    for manifest in workspace {
        assert_eq!(classify_manifest(manifest), ManifestStatus::Workspace, "{manifest}");
    }
    assert_eq!(classify_manifest("package = { name = \"a\" }\n"), ManifestStatus::Package);
    assert_eq!(classify_manifest("package.name = \"a\"\n"), ManifestStatus::Package);
    assert_eq!(classify_manifest("workspace = 1\n"), ManifestStatus::Other);
}
