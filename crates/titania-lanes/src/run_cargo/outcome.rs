#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;
use std::{collections::BTreeSet, path::Path};

#[cfg(unix)]
use titania_core::FailureError;

use titania_core::{
    CommandEvidence, Digest, Finding as CoreFinding, LaneEvidence, Location, ProcessTermination,
    TargetProject, WorkspacePath,
};

use super::{
    CargoLane, RunCargoError,
    args::{args_for_lane, core_lane, version_args},
    harness::{HarnessError, custom_harness_names, verify_programs},
};
use crate::{CommandIn, Finding, FindingSpan, LaneReport, RuleId, collect_rust_inventory};

const TEST_INCOMPLETE_RULE: &str = "INTEGRITY_TEST_RUN_INCOMPLETE";

pub(super) fn clean_outcome(
    target: &TargetProject,
    lane: CargoLane,
    extra_args: &[String],
    output: &crate::CommandOutput,
) -> Result<titania_core::LaneOutcome, RunCargoError> {
    let evidence = LaneEvidence::new(
        command_evidence(lane, extra_args)?,
        tool_version(target, lane)?,
        process_termination(output.status()),
        Digest::from_bytes(output.stdout()),
    )
    .map_err(RunCargoError::Outcome)?;
    Ok(titania_core::LaneOutcome::Clean { evidence })
}

pub(super) fn test_outcome(
    target: &TargetProject,
    lane: CargoLane,
    extra_args: &[String],
    output: &crate::CommandOutput,
) -> Result<titania_core::LaneOutcome, RunCargoError> {
    let stdout = String::from_utf8_lossy(output.stdout());
    let stderr = String::from_utf8_lossy(output.stderr());
    match verify_programs(&stdout, &stderr, &custom_harnesses(target.as_std_path())?) {
        Ok(()) => clean_outcome(target, lane, extra_args, output),
        Err(error) => incomplete_outcome(lane, &error),
    }
}

fn custom_harnesses(root: &Path) -> Result<BTreeSet<String>, RunCargoError> {
    let inventory = collect_rust_inventory(root)
        .map_err(|error| RunCargoError::Manifests(error.to_string()))?;
    inventory.crate_roots.iter().try_fold(BTreeSet::new(), |mut names, crate_root| {
        let path = root.join(crate_root).join("Cargo.toml");
        let manifest = std::fs::read_to_string(&path)
            .map_err(|error| RunCargoError::Manifests(format!("{}: {error}", path.display())))?;
        names.extend(custom_harness_names(&manifest));
        Ok(names)
    })
}

fn incomplete_outcome(
    lane: CargoLane,
    error: &HarnessError,
) -> Result<titania_core::LaneOutcome, RunCargoError> {
    let rule = RuleId::new(TEST_INCOMPLETE_RULE).map_err(|rule_error| {
        RunCargoError::Rule(format!("invalid rule id {TEST_INCOMPLETE_RULE}: {rule_error}"))
    })?;
    let message = format!("the test run is not proven complete: {error}");
    let mut report = LaneReport::new();
    report.push(Finding::new(rule, "Cargo.toml", 0, message));
    Ok(findings_outcome(lane, &report))
}

fn command_evidence(
    lane: CargoLane,
    extra_args: &[String],
) -> Result<CommandEvidence, RunCargoError> {
    CommandEvidence::new(String::from("cargo"), argv_for_lane(lane, extra_args))
        .map_err(RunCargoError::Outcome)
}

fn argv_for_lane(lane: CargoLane, extra_args: &[String]) -> Box<[String]> {
    std::iter::once(String::from("cargo"))
        .chain(args_for_lane(lane).iter().map(|arg| (*arg).to_owned()))
        .chain(extra_args.iter().cloned())
        .collect()
}

fn tool_version(target: &TargetProject, lane: CargoLane) -> Result<String, RunCargoError> {
    let mut command = CommandIn::new(target, "cargo").map_err(RunCargoError::Command)?;
    let _ = command.inherit_env();
    let _ = command.args(version_args(lane));
    let output = command.run_capture().map_err(RunCargoError::Command)?;
    let stdout = output.stdout_str().map_err(RunCargoError::Command)?;
    stdout.lines().find(|line| !line.trim().is_empty()).map_or_else(
        || Err(RunCargoError::ToolVersion(String::from("version command produced no output"))),
        |version_line| Ok(version_line.to_owned()),
    )
}

pub(super) fn process_termination(status: std::process::ExitStatus) -> ProcessTermination {
    status
        .code()
        .map_or_else(|| termination_from_signal(status), |code| ProcessTermination::Exited { code })
}

#[cfg(unix)]
fn termination_from_signal(status: std::process::ExitStatus) -> ProcessTermination {
    let Some(signal) = status.signal() else {
        return ProcessTermination::SpawnFailed;
    };
    match ProcessTermination::signaled(signal) {
        Ok(termination) => termination,
        Err(FailureError::InvalidSignal(_)) => ProcessTermination::SpawnFailed,
    }
}

#[cfg(not(unix))]
fn termination_from_signal(_status: std::process::ExitStatus) -> ProcessTermination {
    ProcessTermination::SpawnFailed
}

pub(super) fn findings_outcome(lane: CargoLane, report: &LaneReport) -> titania_core::LaneOutcome {
    let findings = report.findings().iter().map(|finding| core_finding(lane, finding)).collect();
    titania_core::LaneOutcome::Findings { findings }
}

fn core_finding(lane: CargoLane, finding: &Finding) -> CoreFinding {
    CoreFinding::reject(
        core_lane(lane),
        finding.rule().clone(),
        finding_location(finding),
        finding.message().to_owned(),
        finding.repair().clone(),
    )
}

fn finding_location(finding: &Finding) -> Location {
    match WorkspacePath::new(finding.path()) {
        Ok(path) if finding.line() > 0 => span_location(&path, finding),
        Ok(path) => Location::manifest(path),
        Err(_) => Location::workspace(),
    }
}

fn span_location(path: &WorkspacePath, finding: &Finding) -> Location {
    let line = finding.line();
    let line_only = FindingSpan { line_start: line, col_start: 0, line_end: line, col_end: 0 };
    let span = finding.span().map_or(line_only, std::convert::identity);
    let located =
        Location::span(path.clone(), span.line_start, span.col_start, span.line_end, span.col_end)
            .or_else(|_| {
                Location::span(
                    path.clone(),
                    line_only.line_start,
                    line_only.col_start,
                    line_only.line_end,
                    line_only.col_end,
                )
            });
    let Ok(location) = located else {
        return Location::workspace();
    };
    location
}

#[cfg(test)]
mod tests {
    use titania_core::{Location, RuleId, WorkspacePath};

    use super::finding_location;
    use crate::Finding;

    #[test]
    fn a_finding_on_line_zero_points_at_the_manifest() {
        let rule = RuleId::new("CLIPPY_UNWRAP_USED").expect("rule id is valid");
        let finding = Finding::new(rule, "Cargo.toml", 0, "lint");
        let path = WorkspacePath::new("Cargo.toml").expect("path is valid");
        assert_eq!(finding_location(&finding), Location::manifest(path));
    }

    fn test_target() -> Result<(tempfile::TempDir, titania_core::TargetProject), std::io::Error> {
        let dir = tempfile::tempdir()?;
        std::fs::write(
            dir.path().join("Cargo.toml"),
            "[package]\nname = \"t\"\nversion = \"0.1.0\"\n",
        )?;
        let target = crate::try_from_path(dir.path()).map_err(std::io::Error::other)?;
        Ok((dir, target))
    }

    fn lane_result(stdout: &[u8], stderr: &[u8]) -> titania_core::LaneOutcome {
        let (_dir, target) = test_target().expect("target fixture builds");
        let output = crate::command::mock_output(0, stdout, stderr).expect("mock output");
        super::test_outcome(&target, super::CargoLane::Test, &[], &output)
            .expect("test outcome is built")
    }

    #[test]
    fn a_program_that_stopped_before_reporting_is_a_rejecting_manifest_finding() {
        let stdout = b"running 3 tests\ntest a ... ok\n";
        let stderr = b"     Running unittests src/lib.rs (target/debug/deps/t-1)\n";
        let titania_core::LaneOutcome::Findings { findings } = lane_result(stdout, stderr) else {
            panic!("an incomplete run must reject");
        };
        let [finding] = &*findings else {
            panic!("exactly one finding is expected");
        };
        assert_eq!(finding.rule_id().to_string(), "INTEGRITY_TEST_RUN_INCOMPLETE");
        assert_eq!(
            finding.location(),
            &Location::manifest(WorkspacePath::new("Cargo.toml").expect("path is valid"))
        );
        assert!(
            finding.message().starts_with(
                "the test run is not proven complete: a test program announced 3 tests but never"
            ),
            "{}",
            finding.message()
        );
    }

    #[test]
    fn a_fully_reported_run_is_clean() {
        let stdout = b"running 1 test\ntest a ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";
        let stderr = b"     Running unittests src/lib.rs (target/debug/deps/t-1)\n";
        assert!(matches!(lane_result(stdout, stderr), titania_core::LaneOutcome::Clean { .. }));
    }

    #[test]
    fn a_silent_program_passes_only_when_its_member_manifest_sets_harness_false() {
        let (dir, target) = test_target().expect("target fixture builds");
        let member = dir.path().join("crates/x");
        std::fs::create_dir_all(&member).expect("member directory");
        std::fs::write(dir.path().join("Cargo.toml"), "[workspace]\nmembers = [\"crates/x\"]\n")
            .expect("workspace manifest");
        let stderr = b"     Running tests/silent.rs (target/debug/deps/silent-1)\n";
        let output = crate::command::mock_output(0, b"", stderr).expect("mock output");
        let clean_with = |harness: &str| {
            std::fs::write(
                member.join("Cargo.toml"),
                format!("[package]\nname = \"x\"\n[[test]]\nname = \"silent\"\n{harness}"),
            )
            .expect("member manifest");
            let outcome = super::test_outcome(&target, super::CargoLane::Test, &[], &output);
            matches!(outcome, Ok(titania_core::LaneOutcome::Clean { .. }))
        };
        assert!(clean_with("harness = false\n"));
        assert!(!clean_with(""));
    }

    #[test]
    fn a_workspace_with_no_test_targets_is_clean() {
        assert!(matches!(lane_result(b"", b""), titania_core::LaneOutcome::Clean { .. }));
    }
}
