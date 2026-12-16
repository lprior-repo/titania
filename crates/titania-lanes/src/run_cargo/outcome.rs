#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;
#[cfg(unix)]
use titania_core::FailureError;

use titania_core::{
    CommandEvidence, Digest, Finding as CoreFinding, LaneEvidence, Location, ProcessTermination,
    TargetProject, WorkspacePath,
};

use super::{
    CargoLane, RunCargoError,
    args::{args_for_lane, core_lane, version_args},
};
use crate::{CommandIn, Finding, FindingSpan, LaneReport};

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
}
