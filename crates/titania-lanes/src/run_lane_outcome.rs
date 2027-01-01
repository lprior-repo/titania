use thiserror::Error;
use titania_core::{
    CatalogRow, CommandEvidence, Digest, Finding as CoreFinding, FindingEffect, GateScope, Lane,
    LaneEvidence, LaneFailure, LaneOutcome, Location, OutcomeError, ProcessTermination,
    TargetProject, WorkspacePath, catalog_rows,
};

use crate::{
    CommandOutput, Finding, LaneReport,
    artifact_writer::{ArtifactWriterError, write_artifact_in, write_lane_artifact},
};

#[derive(Debug, Error)]
pub(super) enum OutcomeBuildError {
    #[error(transparent)]
    Outcome(#[from] OutcomeError),
    #[error(transparent)]
    Artifact(#[from] ArtifactWriterError),
}

pub(super) fn outcome_from_report(
    lane: Lane,
    report: &LaneReport,
    tool_version: &'static str,
) -> Result<LaneOutcome, OutcomeBuildError> {
    if report.is_clean() {
        return clean_outcome(lane, tool_version, report.render().as_bytes());
    }
    Ok(findings_outcome(lane, report))
}

pub(super) fn findings_outcome(lane: Lane, report: &LaneReport) -> LaneOutcome {
    let findings = report.findings().iter().map(|finding| core_finding(lane, finding)).collect();
    LaneOutcome::Findings { findings }
}

pub(super) fn clean_outcome_unchecked(
    lane: Lane,
    tool_version: &'static str,
    digest_seed: &[u8],
) -> LaneOutcome {
    match clean_outcome(lane, tool_version, digest_seed) {
        Ok(outcome) => outcome,
        Err(error) => LaneOutcome::Failed {
            failure: LaneFailure::Suspicious {
                tool: String::from("titania-check"),
                evidence: error.to_string(),
            },
        },
    }
}

pub(super) fn write_artifacts(
    target: &TargetProject,
    lane: Lane,
    outcome: &LaneOutcome,
) -> Result<(), OutcomeBuildError> {
    if matches!(lane, Lane::Kani | Lane::Mutants) {
        let _path = write_artifact_in(target.as_std_path(), "extended", lane, outcome)?;
        return Ok(());
    }
    containing_scopes(lane)
        .iter()
        .try_for_each(|scope| {
            write_lane_artifact(target.as_std_path(), *scope, lane, outcome).map(|_path| ())
        })
        .map_err(Into::into)
}

pub(super) fn process_termination(output: &CommandOutput) -> ProcessTermination {
    super::run_cargo::process_termination(output.status())
}

fn core_finding(lane: Lane, finding: &Finding) -> CoreFinding {
    let build = if is_informational(lane, finding) {
        CoreFinding::informational
    } else {
        CoreFinding::reject
    };
    build(
        lane,
        finding.rule().clone(),
        legacy_location(finding),
        finding.message().to_owned(),
        finding.repair().clone(),
    )
}

fn is_informational(lane: Lane, finding: &Finding) -> bool {
    match catalog_effect(finding.rule().as_str()) {
        Some(FindingEffect::Informational) => true,
        Some(FindingEffect::Reject) => {
            finding.is_informational() && (lane == Lane::Deny || is_approved_change(finding))
        }
        None => finding.is_informational(),
    }
}

fn is_approved_change(finding: &Finding) -> bool {
    finding.rule().as_str().starts_with("INTEGRITY_") && finding.message().starts_with("approved: ")
}

fn catalog_effect(rule_id: &str) -> Option<FindingEffect> {
    catalog_rows().iter().find(|row| row.rule_id == rule_id).and_then(CatalogRow::finding_effect)
}

fn legacy_location(finding: &Finding) -> Location {
    if let Some(dependency) = finding.dependency() {
        return Location::dependency(dependency.name().to_owned(), dependency.version().to_owned());
    }
    if finding.line() == 0 {
        return Location::workspace();
    }
    WorkspacePath::new(finding.path())
        .map_or_else(|_| Location::workspace(), |path| legacy_span(path, finding.line()))
}

fn legacy_span(path: WorkspacePath, line: u32) -> Location {
    let Ok(location) = Location::span(path, line, 0, line, 1) else {
        return Location::workspace();
    };
    location
}

fn clean_outcome(
    lane: Lane,
    tool_version: &'static str,
    digest_seed: &[u8],
) -> Result<LaneOutcome, OutcomeBuildError> {
    let command = CommandEvidence::new(
        String::from("titania-check"),
        Box::from([
            String::from("titania-check"),
            String::from("run-lane"),
            String::from(lane_cli_name(lane)),
        ]),
    )?;
    let evidence = LaneEvidence::new(
        command,
        String::from(tool_version),
        ProcessTermination::Exited { code: 0 },
        Digest::from_bytes(digest_seed),
    )?;
    Ok(LaneOutcome::Clean { evidence })
}

const fn containing_scopes(lane: Lane) -> &'static [GateScope] {
    match lane {
        Lane::Fmt
        | Lane::Compile
        | Lane::Clippy
        | Lane::AstGrep
        | Lane::Dylint
        | Lane::PanicScan
        | Lane::PolicyScan => EDIT_PREPUSH_RELEASE,
        Lane::Test | Lane::Deny => PREPUSH_RELEASE,
        Lane::Build => RELEASE_ONLY,
        Lane::Kani | Lane::Mutants => NO_SCOPES,
    }
}
const EDIT_PREPUSH_RELEASE: &[GateScope] =
    &[GateScope::Edit, GateScope::Prepush, GateScope::Release];
const PREPUSH_RELEASE: &[GateScope] = &[GateScope::Prepush, GateScope::Release];
const RELEASE_ONLY: &[GateScope] = &[GateScope::Release];
const NO_SCOPES: &[GateScope] = &[];

const fn lane_cli_name(lane: Lane) -> &'static str {
    match lane {
        Lane::Fmt => "fmt",
        Lane::Compile => "compile",
        Lane::Clippy => "clippy",
        Lane::AstGrep => "ast-grep",
        Lane::Dylint => "dylint",
        Lane::PanicScan => "panic-scan",
        Lane::PolicyScan => "policy-scan",
        Lane::Test => "test",
        Lane::Deny => "deny",
        Lane::Build => "build",
        Lane::Kani => "kani",
        Lane::Mutants => "mutants",
    }
}

#[cfg(test)]
mod tests {
    use super::{CoreFinding, Finding, GateScope, Lane, Location, containing_scopes, core_finding};
    use crate::{DependencyRef, RuleId};

    fn deny_finding(rule: &str) -> Finding {
        Finding::new(RuleId::new(rule).unwrap(), "cargo-deny", 0, "m")
            .with_dependency(DependencyRef::new(String::from("serde"), String::from("1.0.193")))
    }

    #[test]
    fn deny_effects_follow_the_catalog_for_every_deny_rule() {
        let expected = [
            ("DENY_ADVISORY", true),
            ("DENY_LICENSE", true),
            ("DENY_BANNED_CRATE", true),
            ("DENY_MULTIPLE_VERSIONS", false),
            ("DENY_UNKNOWN_REGISTRY", true),
            ("DENY_UNKNOWN_GIT", true),
            ("DENY_UNKNOWN", true),
            ("DENY_WILDCARD_DEPENDENCY", true),
            ("DENY_MALFORMED_OUTPUT", true),
            ("DENY_INFRA_FAILURE", true),
        ];
        expected.iter().for_each(|(rule, is_reject)| {
            let core: CoreFinding = core_finding(Lane::Deny, &deny_finding(rule));
            assert_eq!(core.is_reject(), *is_reject, "{rule}");
            assert_eq!(core.is_informational(), !*is_reject, "{rule}");
        });
    }

    #[test]
    fn dependency_findings_emit_dependency_location() {
        let core = core_finding(Lane::Deny, &deny_finding("DENY_ADVISORY"));
        assert_eq!(
            core.location(),
            &Location::dependency(String::from("serde"), String::from("1.0.193"))
        );
        assert!(!core.location().is_span());
    }

    #[test]
    fn severity_informational_flag_downgrades_a_reject_rule() {
        let finding = deny_finding("DENY_UNKNOWN").with_informational(true);
        let core = core_finding(Lane::Deny, &finding);
        assert!(core.is_informational());
        assert!(!core.is_reject());
    }

    fn effect_of(lane: Lane, rule: &str, message: &str) -> bool {
        let finding = Finding::new(RuleId::new(rule).unwrap(), "src/lib.rs", 3, message)
            .with_informational(true);
        core_finding(lane, &finding).is_informational()
    }

    #[test]
    fn a_producer_cannot_downgrade_a_catalog_reject_rule() {
        assert!(!effect_of(Lane::AstGrep, "BYPASS_ALLOW_ATTR", "approved: m"));
        assert!(!effect_of(Lane::PolicyScan, "INTEGRITY_PROTECTED_FILE", "clippy.toml: m"));
    }

    #[test]
    fn an_approved_change_and_an_informational_rule_stay_informational() {
        assert!(effect_of(
            Lane::PolicyScan,
            "INTEGRITY_PROTECTED_FILE",
            "approved: clippy.toml: m"
        ));
        assert!(effect_of(Lane::PolicyScan, "INTEGRITY_UNCHECKED_TARGET", "src/lib.rs: m"));
    }

    #[test]
    fn dependency_location_serializes_with_crate_name_and_version() {
        let core = core_finding(Lane::Deny, &deny_finding("DENY_ADVISORY"));
        let value = serde_json::to_value(core.location()).unwrap();
        assert_eq!(
            value,
            serde_json::json!({"Dependency": {"crate_name": "serde", "version": "1.0.193"}})
        );
    }

    #[test]
    fn dependency_free_deny_finding_is_workspace_location() {
        let finding = Finding::new(RuleId::new("DENY_UNKNOWN").unwrap(), "WTFPL", 0, "m");
        assert_eq!(core_finding(Lane::Deny, &finding).location(), &Location::workspace());
    }

    #[test]
    fn native_lanes_replace_clean_with_skipped_in_extended_only() {
        use titania_core::{ArtifactOutcome, LaneArtifact, LaneOutcome, SkipReason, ToolKind};

        let dir = tempfile::tempdir().unwrap();
        let target = super::TargetProject::try_from_path_string(
            camino::Utf8Path::from_path(dir.path()).unwrap(),
        )
        .unwrap();
        let out = dir.path().join(".titania/out");
        for (lane, tool, file) in [
            (Lane::Kani, ToolKind::CargoKani, "kani.json"),
            (Lane::Mutants, ToolKind::CargoMutants, "mutants.json"),
        ] {
            let clean = super::clean_outcome(lane, "1.0", b"ok").unwrap();
            let skipped = LaneOutcome::Skipped { reason: SkipReason::ToolUnavailable(tool) };
            for outcome in [clean, skipped] {
                super::write_artifacts(&target, lane, &outcome).unwrap();
                let expected = LaneArtifact::new(lane, ArtifactOutcome::from(&outcome));
                assert_eq!(
                    std::fs::read(out.join("extended").join(file)).unwrap(),
                    serde_json::to_vec_pretty(&expected).unwrap()
                );
            }
        }
        assert!(!out.join("release").exists());
        assert!(!out.join("edit").exists());
        assert!(!out.join("prepush").exists());
    }

    const SCOPES: &[GateScope] = &[GateScope::Edit, GateScope::Prepush, GateScope::Release];

    const ALL_LANES: &[Lane] = &[
        Lane::Fmt,
        Lane::Compile,
        Lane::Clippy,
        Lane::AstGrep,
        Lane::Dylint,
        Lane::PanicScan,
        Lane::PolicyScan,
        Lane::Test,
        Lane::Deny,
        Lane::Build,
        Lane::Kani,
        Lane::Mutants,
    ];

    #[test]
    fn containing_scopes_exactly_match_gate_membership() {
        ALL_LANES.iter().copied().for_each(|lane| {
            let expected = SCOPES
                .iter()
                .copied()
                .filter(|scope| scope.lanes().contains(&lane))
                .collect::<Vec<_>>();

            assert_eq!(containing_scopes(lane), expected.as_slice(), "lane {lane:?}");
        });
    }
}
