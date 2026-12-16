use camino::Utf8PathBuf;
use titania_core::{
    Lane, Location, ManifestKind, ManifestObservation, ManifestStatus, OutcomeError, RuleId,
    RuleIdError, TargetObservation, TextRange, WorkspacePath, select_target_observation,
};

fn rule_id_of_len(len: usize) -> String {
    let mut id = String::from("AB_");
    id.extend(std::iter::repeat_n('C', len.saturating_sub(3)));
    id
}

#[test]
fn rule_id_accepts_exactly_max_len_and_rejects_one_more() {
    let at_limit = rule_id_of_len(RuleId::MAX_LEN);
    assert_eq!(at_limit.len(), 96);
    assert!(RuleId::new(&at_limit).is_ok(), "a {}-byte id must be accepted", at_limit.len());

    let over_limit = rule_id_of_len(RuleId::MAX_LEN + 1);
    assert_eq!(RuleId::new(&over_limit), Err(RuleIdError::TooLong(97)));
}

#[test]
fn only_compiling_lanes_depend_on_compile() {
    for lane in [Lane::Clippy, Lane::Test, Lane::Build] {
        assert!(lane.depends_on_compile(), "{lane} must depend on compile");
    }
    for lane in [Lane::Fmt, Lane::Compile, Lane::Deny, Lane::Kani, Lane::Mutants] {
        assert!(!lane.depends_on_compile(), "{lane} must not depend on compile");
    }
}

#[test]
fn adjacent_text_ranges_do_not_overlap() {
    let left = TextRange::new(0, 5).expect("valid range");
    let right = TextRange::new(5, 10).expect("valid range");
    let straddling = TextRange::new(4, 6).expect("valid range");
    assert!(!left.overlaps(right));
    assert!(!right.overlaps(left));
    assert!(left.overlaps(straddling));
    assert!(straddling.overlaps(right));
}

#[test]
fn workspace_path_allows_a_space_but_not_a_control_byte() {
    assert!(WorkspacePath::new("src/my file.rs").is_ok());
    assert!(WorkspacePath::new("src/my\u{1f}file.rs").is_err());
}

#[test]
fn workspace_location_is_not_a_span() {
    assert!(!Location::workspace().is_span());
}

#[test]
fn argv0_mismatch_shows_short_values_whole() {
    let err = OutcomeError::Argv0Mismatch {
        expected: String::from("cargo"),
        found: String::from("rustc"),
    };
    assert_eq!(err.to_string(), "argv[0] (rustc) must equal executable (cargo)");
}

#[test]
fn argv0_mismatch_truncates_only_past_the_display_budget() {
    let at_budget = "y".repeat(197);
    let err =
        OutcomeError::Argv0Mismatch { expected: String::from("cargo"), found: at_budget.clone() };
    assert_eq!(err.to_string(), format!("argv[0] ({at_budget}) must equal executable (cargo)"));

    let over_budget = "y".repeat(198);
    let err = OutcomeError::Argv0Mismatch { expected: String::from("cargo"), found: over_budget };
    assert_eq!(err.to_string(), format!("argv[0] ({at_budget}…) must equal executable (cargo)"));
}

#[test]
fn target_observation_follows_the_selected_root() {
    let observations = [
        TargetObservation::new(Utf8PathBuf::from("/work/a"), true, ManifestKind::File),
        TargetObservation::new(Utf8PathBuf::from("/work/b"), true, ManifestKind::File),
    ];
    let manifests = [ManifestObservation {
        root: Utf8PathBuf::from("/work/b"),
        manifest_path: Utf8PathBuf::from("/work/b/Cargo.toml"),
        status: ManifestStatus::Workspace,
    }];
    let selected = select_target_observation(&observations, &manifests).expect("root selected");
    assert_eq!(selected.root, Utf8PathBuf::from("/work/b"));
}

#[test]
fn lane_failure_names_its_tool() {
    let failure = titania_core::LaneFailure::Infra {
        tool: String::from("cargo-fmt"),
        reason: String::from("binary not found"),
    };
    assert_eq!(failure.tool(), "cargo-fmt");
}

#[test]
fn target_project_manifest_sits_at_its_root() {
    let project =
        titania_core::TargetProject::try_from_path_string(camino::Utf8Path::new("/work/a"))
            .expect("absolute path");
    assert_eq!(project.manifest_path(), Utf8PathBuf::from("/work/a/Cargo.toml"));
}

#[test]
fn gate_scopes_have_their_names() {
    assert_eq!(titania_core::GateScope::Edit.name(), "edit");
    assert_eq!(titania_core::GateScope::Prepush.name(), "prepush");
    assert_eq!(titania_core::GateScope::Release.name(), "release");
}

#[test]
fn repair_hint_classes_have_their_names() {
    assert_eq!(titania_core::RepairHintClass::Patch.as_str(), "Patch");
    assert_eq!(titania_core::RepairHintClass::RequiresHumanReview.as_str(), "RequiresHumanReview");
}

#[test]
fn workspace_paths_read_back_as_str() {
    let path = titania_core::WorkspacePath::new("src/a.rs").expect("path is valid");
    let text: &str = path.as_ref();
    assert_eq!(text, "src/a.rs");
}

#[test]
fn a_receipt_lane_keeps_its_unclean_flag() {
    let digest = titania_core::Digest::from_bytes(b"evidence");
    let lane = titania_core::LaneReceipt::new(titania_core::Lane::Fmt, digest, false);
    assert!(!lane.clean());
}
