use std::path::{Path, PathBuf};

use titania_core::{Lane, LaneFailure, LaneOutcome, TargetProject};

use crate::{
    CommandIn, CommandOutput, Finding, LaneError, LaneReport, RuleId,
    dylint_lane::{
        DylintLibStaging, DylintLoad, DylintProbe, path_needs_staging, probe_dylint_toolchain,
    },
};

const CARGO_DYLINT_TOOL: &str = "cargo-dylint";
const DYLINT_LOAD_FAILURE_MARKER: &str = "could not find `dylint_version` in `";
const CAPTURED_OUTPUT_INDENT: &str = "  ";
const CAPTURED_OUTPUT_MARKERS: &[&str] = &["--- stdout", "--- stderr"];
const DYLINT_LOCATION_LOOKAHEAD: usize = 6;
const DYLINT_BASE_ARGS: &[&str] =
    &["dylint", "--workspace", "--all", "--", "--lib", "--bins", "--examples"];
const DYLINT_RULE_IDS: &[&str] = &[
    "FUNC_UNWRAP_USED",
    "FUNC_EXPECT_USED",
    "FUNC_UNWRAP_OR",
    "FUNC_RESULT_OK",
    "BOUNDED_EXECUTION_UNBOUNDED_LOOP",
    "BOUNDED_EXECUTION_UNBOUNDED_ITERATOR",
    "HOLZMAN_PANIC_PANIC",
    "HOLZMAN_PANIC_ASSERT",
    "HOLZMAN_PANIC_ASSERT_EQ",
    "HOLZMAN_PANIC_ASSERT_NE",
    "HOLZMAN_PANIC_TODO",
    "HOLZMAN_PANIC_UNIMPLEMENTED",
    "HOLZMAN_PANIC_UNREACHABLE",
    "HOLZMAN_PANIC_DBG",
    "BYPASS_PUB_ALLOW",
    "BYPASS_ATTR_CONTEXT",
    "BYPASS_REQUIRED_LINT_WEAKENING",
    "BYPASS_INTERNAL_UNSTABLE",
    "BYPASS_INTERNAL_UNSAFE",
];

pub(super) fn outcome(target: &TargetProject) -> LaneOutcome {
    let load = match probe_dylint_toolchain(target) {
        DylintProbe::Infra(failure, _) => {
            return LaneOutcome::Failed { failure };
        }
        DylintProbe::Ready(load) => load,
    };

    let (effective_path, _staging) = match resolve_effective_lib_path(&load, target) {
        Ok(pair) => pair,
        Err(failure) => return LaneOutcome::Failed { failure },
    };

    let args = match cargo_dylint_args(effective_path.as_deref()) {
        Ok(args) => args,
        Err(failure) => return LaneOutcome::Failed { failure },
    };

    let output = match dylint_output(target, &args) {
        Ok(output) => output,
        Err(error) => return failure_outcome(&error),
    };

    if output.success() {
        return success_outcome(target, &output);
    }
    nonzero_outcome(target, &output, effective_path.as_deref())
}

fn success_outcome(target: &TargetProject, output: &CommandOutput) -> LaneOutcome {
    match dylint_report(target, output) {
        Ok(report) if !report.is_clean() => {
            super::run_lane_outcome::findings_outcome(Lane::Dylint, &report)
        }
        Ok(_) => super::run_lane_outcome::clean_outcome_unchecked(
            Lane::Dylint,
            CARGO_DYLINT_TOOL,
            output.stdout(),
        ),
        Err(failure) => LaneOutcome::Failed { failure },
    }
}

type StagedLibPath = (Option<PathBuf>, Option<DylintLibStaging>);

fn resolve_effective_lib_path(
    load: &DylintLoad,
    target: &TargetProject,
) -> Result<StagedLibPath, LaneFailure> {
    match load {
        DylintLoad::Metadata => Ok((None, None)),
        DylintLoad::LibraryPath { path, .. } => Ok(stage_if_needed(path, target)?),
    }
}

fn stage_if_needed(path: &Path, target: &TargetProject) -> Result<StagedLibPath, LaneFailure> {
    let staging =
        if path_needs_staging(path) { Some(DylintLibStaging::stage(path, target)?) } else { None };
    let effective_path =
        staging.as_ref().map_or_else(|| path.to_owned(), |s| s.lib_path().to_owned());
    Ok((Some(effective_path), staging))
}

fn cargo_dylint_args(effective_path: Option<&Path>) -> Result<Vec<String>, LaneFailure> {
    let args = base_dylint_args();
    match effective_path {
        None => Ok(args),
        Some(path) => args_with_library_path(args, path),
    }
}

fn base_dylint_args() -> Vec<String> {
    DYLINT_BASE_ARGS.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>()
}

fn args_with_library_path(mut args: Vec<String>, path: &Path) -> Result<Vec<String>, LaneFailure> {
    let path_text = library_path_text(path)?;
    let separator_index = args.iter().position(|arg| arg == "--").map_or(args.len(), |index| index);
    args.insert(separator_index, path_text.to_owned());
    args.insert(separator_index, String::from("--lib-path"));
    Ok(args)
}

fn library_path_text(path: &Path) -> Result<&str, LaneFailure> {
    path.to_str().ok_or_else(|| LaneFailure::Infra {
        tool: String::from(CARGO_DYLINT_TOOL),
        reason: format!("Dylint library path is not valid UTF-8: {}", path.display()),
    })
}

fn dylint_output(target: &TargetProject, args: &[String]) -> Result<CommandOutput, LaneError> {
    let mut command = CommandIn::new(target, "cargo")?;
    let _ = command.inherit_env().env("CARGO_TERM_COLOR", "never").args_strings(args);
    command.run_capture_raw()
}

fn nonzero_outcome(
    target: &TargetProject,
    output: &CommandOutput,
    expected_lib_path: Option<&Path>,
) -> LaneOutcome {
    let report = match dylint_report(target, output) {
        Ok(report) => report,
        Err(failure) => return LaneOutcome::Failed { failure },
    };
    if !report.is_clean() {
        return super::run_lane_outcome::findings_outcome(Lane::Dylint, &report);
    }
    if let Some(failure) = load_failure(output, expected_lib_path) {
        return LaneOutcome::Failed { failure };
    }
    LaneOutcome::Failed {
        failure: LaneFailure::Suspicious {
            tool: String::from(CARGO_DYLINT_TOOL),
            evidence: failure_evidence(output),
        },
    }
}

fn load_failure(output: &CommandOutput, expected_lib_path: Option<&Path>) -> Option<LaneFailure> {
    let text = match combined_output(output) {
        Ok(text) => text,
        Err(_output_error) => return None,
    };
    let line = text.lines().find(|line| is_driver_load_failure(line, expected_lib_path))?;
    Some(LaneFailure::Infra {
        tool: String::from(CARGO_DYLINT_TOOL),
        reason: format!("cargo-dylint could not load the dylint library: {}", line.trim()),
    })
}

fn is_driver_load_failure(line: &str, expected_lib_path: Option<&Path>) -> bool {
    let Some(expected) = expected_lib_path else {
        return false;
    };
    let Some((_, rest)) = line.split_once(DYLINT_LOAD_FAILURE_MARKER) else {
        return false;
    };
    let Some((quoted_path, _)) = rest.split_once('`') else {
        return false;
    };
    quoted_path_names_expected_lib(quoted_path, expected)
}

fn quoted_path_names_expected_lib(quoted_path: &str, expected: &Path) -> bool {
    expected.to_str().is_some_and(|text| text == quoted_path)
        || canonical_path_text(expected).is_some_and(|text| text == quoted_path)
}

fn canonical_path_text(path: &Path) -> Option<String> {
    let Ok(canonical) = std::fs::canonicalize(path) else {
        return None;
    };
    canonical.to_str().map(str::to_owned)
}

fn dylint_report(
    target: &TargetProject,
    output: &CommandOutput,
) -> Result<LaneReport, LaneFailure> {
    let text = combined_output(output)?;
    let captured = text.lines().collect::<Vec<_>>();
    let lines = diagnostic_stream_lines(&captured);
    lines.iter().enumerate().try_fold(LaneReport::new(), |report, (position, line)| {
        add_dylint_line_finding(target, &lines, position, line, report)
    })
}

fn diagnostic_stream_lines<'a>(lines: &[&'a str]) -> Vec<&'a str> {
    let auxiliary = auxiliary_sections(lines);
    lines
        .iter()
        .copied()
        .zip(auxiliary.iter().copied())
        .map(|(line, is_auxiliary)| if is_auxiliary { "" } else { line })
        .collect()
}

fn auxiliary_sections(lines: &[&str]) -> Vec<bool> {
    lines
        .iter()
        .scan(false, |in_section, line| Some(section_membership(in_section, line)))
        .collect()
}

fn section_membership(in_section: &mut bool, line: &str) -> bool {
    if is_captured_output_marker(line) {
        *in_section = true;
    } else if *in_section && !is_captured_output_line(line) {
        *in_section = false;
    }
    *in_section
}

fn is_captured_output_marker(line: &str) -> bool {
    CAPTURED_OUTPUT_MARKERS.contains(&line.trim())
}

fn is_captured_output_line(line: &str) -> bool {
    line.is_empty() || line.starts_with(CAPTURED_OUTPUT_INDENT)
}

fn combined_output(output: &CommandOutput) -> Result<String, LaneFailure> {
    let stdout = output.stdout_str().map_err(|error| lane_error_failure(&error))?;
    let stderr = output.stderr_str().map_err(|error| lane_error_failure(&error))?;
    Ok(format!("{stdout}\n{stderr}"))
}

fn add_dylint_line_finding(
    target: &TargetProject,
    lines: &[&str],
    position: usize,
    line: &str,
    mut report: LaneReport,
) -> Result<LaneReport, LaneFailure> {
    let Some(rule_id) = dylint_rule_id(line) else {
        return Ok(report);
    };
    report.push(dylint_finding(target, lines, position, line, rule_id)?);
    Ok(report)
}

fn dylint_rule_id(line: &str) -> Option<&'static str> {
    let message = diagnostic_header_message(line)?;
    let token = message.split(|ch: char| !is_rule_id_char(ch)).next()?;
    let rule_id = DYLINT_RULE_IDS.iter().copied().find(|candidate| *candidate == token)?;
    message.get(rule_id.len()..)?.starts_with(':').then_some(rule_id)
}

fn diagnostic_header_message(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    trimmed.strip_prefix("error: ").or_else(|| trimmed.strip_prefix("warning: "))
}

const fn is_rule_id_char(ch: char) -> bool {
    matches!(ch, 'A'..='Z' | '0'..='9' | '_')
}

fn dylint_finding(
    target: &TargetProject,
    lines: &[&str],
    position: usize,
    line: &str,
    rule_id: &'static str,
) -> Result<Finding, LaneFailure> {
    let rule = RuleId::new(rule_id).map_err(|error| LaneFailure::Infra {
        tool: String::from(CARGO_DYLINT_TOOL),
        reason: format!("invalid Dylint rule id {rule_id}: {error}"),
    })?;
    let location = nearest_location(target, lines, position);
    Ok(Finding::new(rule, location.path, location.line, dylint_message(rule_id, line)))
}

fn dylint_message(rule_id: &str, line: &str) -> String {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        format!("{rule_id} emitted by cargo-dylint")
    } else {
        trimmed.to_owned()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DiagnosticLocation {
    path: String,
    line: u32,
}

impl DiagnosticLocation {
    const fn workspace() -> Self {
        Self { path: String::new(), line: 0 }
    }
}

enum LocationSearch {
    Found(DiagnosticLocation),
    Missing,
}

impl LocationSearch {
    fn into_location(self) -> DiagnosticLocation {
        match self {
            Self::Found(location) => location,
            Self::Missing => DiagnosticLocation::workspace(),
        }
    }
}

fn nearest_location(target: &TargetProject, lines: &[&str], position: usize) -> DiagnosticLocation {
    next_location(target, lines, position).into_location()
}

fn next_location(target: &TargetProject, lines: &[&str], position: usize) -> LocationSearch {
    location_search(
        lines
            .iter()
            .enumerate()
            .skip(position)
            .take(DYLINT_LOCATION_LOOKAHEAD)
            .take_while(|(index, line)| *index == position || continues_diagnostic_block(line))
            .find_map(|(_, line)| parse_diagnostic_location(target, line)),
    )
}

fn continues_diagnostic_block(line: &str) -> bool {
    !line.trim().is_empty() && diagnostic_header_message(line).is_none()
}

fn location_search(location: Option<DiagnosticLocation>) -> LocationSearch {
    location.map_or(LocationSearch::Missing, LocationSearch::Found)
}

fn parse_diagnostic_location(target: &TargetProject, line: &str) -> Option<DiagnosticLocation> {
    let trimmed = line.trim_start();
    if let Some(rest) = trimmed.strip_prefix("-->") {
        return parse_colon_location(target, rest.trim_start());
    }
    parse_colon_location(target, trimmed)
}

fn parse_colon_location(target: &TargetProject, text: &str) -> Option<DiagnosticLocation> {
    let (path_and_line, column_text) = text.rsplit_once(':')?;
    let (path, line_text) = path_and_line.rsplit_once(':')?;
    let trimmed_path = path.trim();
    let Ok(line) = line_text.parse::<u32>() else {
        return None;
    };
    let Ok(column) = column_text.trim().parse::<u32>() else {
        return None;
    };
    if trimmed_path.is_empty() || line == 0 || column == 0 {
        return None;
    }
    Some(DiagnosticLocation {
        path: relative_output_path(target.as_std_path(), trimmed_path),
        line,
    })
}

fn relative_output_path(root: &Path, path: &str) -> String {
    let candidate = Path::new(path);
    if !candidate.is_absolute() {
        return path.to_owned();
    }
    let Ok(stripped) = candidate.strip_prefix(root) else {
        return path.to_owned();
    };
    stripped.to_str().map_or_else(|| path.to_owned(), ToOwned::to_owned)
}

fn failure_evidence(output: &CommandOutput) -> String {
    output
        .stderr_str()
        .map_or_else(|_| String::from("<non-UTF-8>"), |stderr| stderr_or_status(stderr, output))
}

fn stderr_or_status(stderr: &str, output: &CommandOutput) -> String {
    if stderr.is_empty() {
        format!("cargo dylint exited with code {:?}", output.status().code())
    } else {
        stderr.to_owned()
    }
}

fn failure_outcome(error: &LaneError) -> LaneOutcome {
    LaneOutcome::Failed { failure: lane_error_failure(error) }
}

fn lane_error_failure(error: &LaneError) -> LaneFailure {
    LaneFailure::Infra { tool: String::from(CARGO_DYLINT_TOOL), reason: error.to_string() }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use titania_core::LaneOutcome;

    use super::{
        CARGO_DYLINT_TOOL, cargo_dylint_args, continues_diagnostic_block, nonzero_outcome,
        parse_colon_location, quoted_path_names_expected_lib, relative_output_path,
        success_outcome,
    };
    use crate::{command::mock_output, current_target_project};

    fn staged_lib_path() -> PathBuf {
        PathBuf::from(
            "/tmp/titania-dylint-4242/libtitania_dylint@nightly-2026-04-27-x86_64-unknown-linux-gnu.so",
        )
    }

    #[test]
    fn env_library_load_uses_lib_path_args() {
        let path = PathBuf::from("/tmp/libtitania_dylint.so");
        let args =
            cargo_dylint_args(Some(path.as_path())).expect("valid UTF-8 path must produce args");

        assert_eq!(
            args,
            vec![
                String::from("dylint"),
                String::from("--workspace"),
                String::from("--all"),
                String::from("--lib-path"),
                path.to_string_lossy().into_owned(),
                String::from("--"),
                String::from("--lib"),
                String::from("--bins"),
                String::from("--examples"),
            ]
        );
    }

    #[test]
    fn metadata_load_does_not_use_lib_path_args() {
        let args = cargo_dylint_args(None).expect("metadata load must produce base args");

        assert_eq!(
            args,
            vec![
                String::from("dylint"),
                String::from("--workspace"),
                String::from("--all"),
                String::from("--"),
                String::from("--lib"),
                String::from("--bins"),
                String::from("--examples"),
            ]
        );
    }

    #[test]
    fn nonzero_bypass_output_becomes_findings() {
        let target = current_target_project().expect("test target project must resolve");
        let output = mock_output(
            1,
            b"",
            b"warning: BYPASS_PUB_ALLOW: public API item weakens lint policy\n  --> src/lib.rs:7:1\n",
        )
        .expect("mock output must build");

        let outcome = nonzero_outcome(&target, &output, None);

        let LaneOutcome::Findings { findings } = outcome else {
            panic!("BYPASS lint output must become findings");
        };
        assert_eq!(findings.len(), 1);
        let first = findings.first().expect("one finding must exist");
        assert_eq!(first.rule_id().as_str(), "BYPASS_PUB_ALLOW");
        assert!(first.location().is_span(), "Dylint arrow location must become a span");
    }

    #[test]
    fn snippet_lines_mentioning_rule_ids_do_not_become_findings() {
        let target = current_target_project().expect("test target project must resolve");
        let stderr = concat!(
            "error: BYPASS_ATTR_CONTEXT: public #[allow(...)] comes from macro expansion\n",
            "  --> crates/titania-dylint/src/functional_surface.rs:56:1\n",
            "   |\n",
            "56 | / impl_lint_pass!(FunctionalSurface => [\n",
            "57 | |     FUNC_UNWRAP_USED,\n",
            "58 | |     FUNC_EXPECT_USED,\n",
            "59 | |     FUNC_UNWRAP_OR,\n",
            "62 | |     BOUNDED_EXECUTION_UNBOUNDED_ITERATOR,\n",
            "63 | | ]);\n",
            "   | |__^\n",
            "   |\n",
            "   = help: write lint exceptions directly in reviewed source or ledger them\n",
            "\n",
            "error: could not compile `titania-dylint` (lib) due to 1 previous error\n",
        );
        let output = mock_output(1, b"", stderr.as_bytes()).expect("mock output must build");

        let outcome = nonzero_outcome(&target, &output, None);

        let LaneOutcome::Findings { findings } = outcome else {
            panic!("one header diagnostic must become exactly one finding");
        };
        assert_eq!(findings.len(), 1);
        let first = findings.first().expect("one finding must exist");
        assert_eq!(first.rule_id().as_str(), "BYPASS_ATTR_CONTEXT");
        let location = first.location();
        assert!(location.is_span(), "header diagnostic location must be a span");
        assert_eq!(
            location.span_file().map(|path| path.as_str()),
            Some("crates/titania-dylint/src/functional_surface.rs")
        );
        assert!(
            format!("{location:?}").contains("line_start: 56"),
            "finding must anchor at the diagnostic arrow line 56: {location:?}"
        );
    }

    #[test]
    fn typed_bypass_rule_ids_survive() {
        let target = current_target_project().expect("test target project must resolve");
        let output = mock_output(
            1,
            b"warning: BYPASS_INTERNAL_UNSAFE: macro uses #[allow_internal_unsafe]\n  --> src/macros.rs:3:1\n",
            b"warning: BYPASS_REQUIRED_LINT_WEAKENING: crate-level allow weakens required lint\n  --> src/lib.rs:1:1\n",
        )
        .expect("mock output must build");

        let outcome = nonzero_outcome(&target, &output, None);

        let LaneOutcome::Findings { findings } = outcome else {
            panic!("BYPASS lint output must become findings");
        };
        let rule_ids =
            findings.iter().map(|finding| finding.rule_id().as_str()).collect::<Vec<_>>();
        assert_eq!(rule_ids, vec!["BYPASS_INTERNAL_UNSAFE", "BYPASS_REQUIRED_LINT_WEAKENING"]);
    }

    #[test]
    fn result_ok_output_becomes_typed_finding() {
        let target = current_target_project().expect("test target project must resolve");
        let output = mock_output(
            1,
            b"",
            b"warning: FUNC_RESULT_OK: replace ok() erasure with explicit typed error handling\n  --> src/lib.rs:9:1\n",
        )
        .expect("mock output must build");

        let outcome = nonzero_outcome(&target, &output, None);

        let LaneOutcome::Findings { findings } = outcome else {
            panic!("FUNC_RESULT_OK output must become findings, not a suspicious failure");
        };
        assert_eq!(findings.len(), 1);
        let first = findings.first().expect("one finding must exist");
        assert_eq!(first.rule_id().as_str(), "FUNC_RESULT_OK");
        assert!(first.is_reject(), "FUNC_RESULT_OK must carry the Reject effect");
        assert_eq!(
            first.repair().class(),
            titania_core::RepairHintClass::RequiresHumanReview,
            "FUNC_RESULT_OK must resolve to its catalog repair hint, not an unmapped fallback"
        );
        assert!(first.location().is_span(), "Dylint arrow location must become a span");
    }

    #[test]
    fn non_bypass_nonzero_remains_suspicious_failure() {
        let target = current_target_project().expect("test target project must resolve");
        let output = mock_output(1, b"", b"error: could not compile fixture\n")
            .expect("mock output must build");

        let outcome = nonzero_outcome(&target, &output, Some(staged_lib_path().as_path()));

        let LaneOutcome::Failed { failure } = outcome else {
            panic!("non-BYPASS output must remain a failure");
        };
        assert_eq!(failure.tool(), CARGO_DYLINT_TOOL);
        assert!(!failure.is_infra(), "compile errors must not become infra failures");
    }

    #[test]
    fn driver_load_failure_becomes_infra_failure() {
        let target = current_target_project().expect("test target project must resolve");
        let output = mock_output(
            1,
            b"",
            b"error: could not find `dylint_version` in `/tmp/libtitania_dylint@nightly.so`\n\nerror: aborting due to 1 previous error\n",
        )
        .expect("mock output must build");

        let outcome =
            nonzero_outcome(&target, &output, Some(Path::new("/tmp/libtitania_dylint@nightly.so")));

        let LaneOutcome::Failed { failure } = outcome else {
            panic!("driver load failure must become a lane failure");
        };
        assert_eq!(failure.tool(), CARGO_DYLINT_TOOL);
        assert!(failure.is_infra(), "driver load failure must be an infra failure: {failure:?}");
    }

    #[test]
    fn forged_marker_with_fake_path_remains_suspicious_failure() {
        let target = current_target_project().expect("test target project must resolve");
        let output = mock_output(
            1,
            b"",
            b"   Compiling forged v0.1.0 (/tmp/forged)\nerror: failed to run custom build command for `forged v0.1.0 (/tmp/forged)`\n\nCaused by:\n  process didn't exit successfully: `/tmp/forged/build-script-build` (exit status: 1)\n  --- stderr\n  error: could not find `dylint_version` in `/tmp/fake.so`\n",
        )
        .expect("mock output must build");

        let outcome =
            nonzero_outcome(&target, &output, Some(Path::new("/tmp/libtitania_dylint@nightly.so")));

        let LaneOutcome::Failed { failure } = outcome else {
            panic!("forged marker output must become a lane failure");
        };
        assert_eq!(failure.tool(), CARGO_DYLINT_TOOL);
        assert!(
            !failure.is_infra(),
            "subject-printed marker naming a fake path must not become an infra failure: {failure:?}"
        );
    }

    #[test]
    fn marker_naming_unversioned_library_remains_suspicious_failure() {
        let target = current_target_project().expect("test target project must resolve");
        let output = mock_output(
            1,
            b"",
            b"error: could not find `dylint_version` in `/tmp/libtitania_dylint.so`\n\nerror: aborting due to 1 previous error\n",
        )
        .expect("mock output must build");

        let outcome =
            nonzero_outcome(&target, &output, Some(Path::new("/tmp/libtitania_dylint@nightly.so")));

        let LaneOutcome::Failed { failure } = outcome else {
            panic!("unversioned marker output must become a lane failure");
        };
        assert_eq!(failure.tool(), CARGO_DYLINT_TOOL);
        assert!(
            !failure.is_infra(),
            "marker without the toolchain-versioned artifact name must not become an infra failure: {failure:?}"
        );
    }

    #[test]
    fn driver_load_failure_naming_staged_path_becomes_infra_failure() {
        let target = current_target_project().expect("test target project must resolve");
        let expected = staged_lib_path();
        let stderr = format!(
            "error: could not find `dylint_version` in `{}`\n\nerror: aborting due to 1 previous error\n",
            expected.display()
        );
        let output = mock_output(1, b"", stderr.as_bytes()).expect("mock output must build");

        let outcome = nonzero_outcome(&target, &output, Some(expected.as_path()));

        let LaneOutcome::Failed { failure } = outcome else {
            panic!("driver load failure naming the staged path must become a lane failure");
        };
        assert_eq!(failure.tool(), CARGO_DYLINT_TOOL);
        assert!(
            failure.is_infra(),
            "driver load failure naming the staged path must be an infra failure: {failure:?}"
        );
    }

    #[test]
    fn forged_marker_naming_public_artifact_path_remains_suspicious_failure() {
        let target = current_target_project().expect("test target project must resolve");
        let expected = staged_lib_path();
        let output = mock_output(
            1,
            b"",
            b"   Compiling forge-named v0.1.0 (/tmp/forge-named)\nerror: failed to run custom build command for `forge-named v0.1.0 (/tmp/forge-named)`\n\nCaused by:\n  process didn't exit successfully: `/tmp/forge-named/build-script-build` (exit status: 1)\n  --- stderr\n  error: could not find `dylint_version` in `/tmp/forged/libtitania_dylint@nightly-2026-04-27.so`\n",
        )
        .expect("mock output must build");

        let outcome = nonzero_outcome(&target, &output, Some(expected.as_path()));

        let LaneOutcome::Failed { failure } = outcome else {
            panic!("forged marker output must become a lane failure");
        };
        assert_eq!(failure.tool(), CARGO_DYLINT_TOOL);
        assert!(
            !failure.is_infra(),
            "subject-printed marker naming a public forged path must not become an infra failure: {failure:?}"
        );
    }

    #[test]
    fn compile_error_marker_naming_forged_path_remains_suspicious_failure() {
        let target = current_target_project().expect("test target project must resolve");
        let expected = staged_lib_path();
        let output = mock_output(
            1,
            b"",
            b"error: could not find `dylint_version` in `/tmp/forged/libtitania_dylint@nightly-2026-04-27.so`\n --> src/lib.rs:1:1\n  |\n1 | compile_error!(\"could not find `dylint_version` in `/tmp/forged/libtitania_dylint@nightly-2026-04-27.so`\");\n  | ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^\n\nerror: aborting due to 1 previous error\n",
        )
        .expect("mock output must build");

        let outcome = nonzero_outcome(&target, &output, Some(expected.as_path()));

        let LaneOutcome::Failed { failure } = outcome else {
            panic!("compile_error marker output must become a lane failure");
        };
        assert_eq!(failure.tool(), CARGO_DYLINT_TOOL);
        assert!(
            !failure.is_infra(),
            "compile_error! carrying the marker text must not become an infra failure: {failure:?}"
        );
    }

    #[test]
    fn marker_without_known_lib_path_remains_suspicious_failure() {
        let target = current_target_project().expect("test target project must resolve");
        let expected = staged_lib_path();
        let stderr = format!(
            "error: could not find `dylint_version` in `{}`\n\nerror: aborting due to 1 previous error\n",
            expected.display()
        );
        let output = mock_output(1, b"", stderr.as_bytes()).expect("mock output must build");

        let outcome = nonzero_outcome(&target, &output, None);

        let LaneOutcome::Failed { failure } = outcome else {
            panic!("marker output without a known lib path must become a lane failure");
        };
        assert_eq!(failure.tool(), CARGO_DYLINT_TOOL);
        assert!(
            !failure.is_infra(),
            "marker line must not become an infra failure when the lane staged no library path: {failure:?}"
        );
    }

    #[test]
    fn marker_naming_other_toolchain_path_remains_suspicious_failure() {
        let target = current_target_project().expect("test target project must resolve");
        let expected = staged_lib_path();
        let output = mock_output(
            1,
            b"",
            b"error: could not find `dylint_version` in `/tmp/titania-dylint-4242/libtitania_dylint@nightly-1999-01-01-x86_64-unknown-linux-gnu.so`\n\nerror: aborting due to 1 previous error\n",
        )
        .expect("mock output must build");

        let outcome = nonzero_outcome(&target, &output, Some(expected.as_path()));

        let LaneOutcome::Failed { failure } = outcome else {
            panic!("other-toolchain marker output must become a lane failure");
        };
        assert_eq!(failure.tool(), CARGO_DYLINT_TOOL);
        assert!(
            !failure.is_infra(),
            "marker naming a different artifact path in the same directory must not become an infra failure: {failure:?}"
        );
    }

    #[test]
    fn forged_header_in_build_script_stderr_section_remains_suspicious_failure() {
        let target = current_target_project().expect("test target project must resolve");
        let stderr = concat!(
            "   Compiling forge v0.1.0 (/tmp/forge)\n",
            "error: failed to run custom build command for `forge v0.1.0 (/tmp/forge)`\n",
            "\n",
            "Caused by:\n",
            "  process didn't exit successfully: `/tmp/forge/build-script-build` (exit status: 1)\n",
            "  --- stderr\n",
            "  error: FUNC_UNWRAP_USED: forged finding minted by a build script\n",
            "  --> src/lib.rs:1:1\n",
        );
        let output = mock_output(1, b"", stderr.as_bytes()).expect("mock output must build");

        let outcome = nonzero_outcome(&target, &output, Some(staged_lib_path().as_path()));

        let LaneOutcome::Failed { failure } = outcome else {
            panic!("forged header in a build-script stderr section must not become findings");
        };
        assert_eq!(failure.tool(), CARGO_DYLINT_TOOL);
        assert!(
            !failure.is_infra(),
            "forged header in captured build-script output must remain a suspicious failure: {failure:?}"
        );
    }

    #[test]
    fn genuine_diagnostic_after_build_script_section_still_becomes_finding() {
        let target = current_target_project().expect("test target project must resolve");
        let stderr = concat!(
            "error: failed to run custom build command for `forge v0.1.0 (/tmp/forge)`\n",
            "\n",
            "Caused by:\n",
            "  process didn't exit successfully: `/tmp/forge/build-script-build` (exit status: 1)\n",
            "  --- stderr\n",
            "  error: FUNC_UNWRAP_USED: forged finding minted by a build script\n",
            "  --> src/lib.rs:1:1\n",
            "\n",
            "error: FUNC_RESULT_OK: genuine diagnostic after the captured output\n",
            "  --> src/real.rs:9:1\n",
        );
        let output = mock_output(1, b"", stderr.as_bytes()).expect("mock output must build");

        let outcome = nonzero_outcome(&target, &output, None);

        let LaneOutcome::Findings { findings } = outcome else {
            panic!("genuine diagnostic after a captured-output section must become a finding");
        };
        assert_eq!(findings.len(), 1);
        let first = findings.first().expect("one finding must exist");
        assert_eq!(first.rule_id().as_str(), "FUNC_RESULT_OK");
        assert_eq!(
            first.location().span_file().map(|path| path.as_str()),
            Some("src/real.rs"),
            "finding after the section must keep its own location"
        );
    }

    #[test]
    fn header_without_arrow_does_not_borrow_earlier_location() {
        let target = current_target_project().expect("test target project must resolve");
        let stderr = concat!(
            "error: FUNC_UNWRAP_USED: genuine diagnostic with its own location\n",
            "  --> src/real.rs:9:1\n",
            "   |\n",
            "9  | let value = option.unwrap();\n",
            "   |\n",
            "\n",
            "error: FUNC_EXPECT_USED: diagnostic without a location line of its own\n",
            "   |\n",
            "   = note: rendered without an arrow line\n",
        );
        let output = mock_output(1, b"", stderr.as_bytes()).expect("mock output must build");

        let outcome = nonzero_outcome(&target, &output, None);

        let LaneOutcome::Findings { findings } = outcome else {
            panic!("two header diagnostics must become two findings");
        };
        assert_eq!(findings.len(), 2);
        let first = findings.first().expect("first finding must exist");
        assert_eq!(first.rule_id().as_str(), "FUNC_UNWRAP_USED");
        assert_eq!(
            first.location().span_file().map(|path| path.as_str()),
            Some("src/real.rs"),
            "first finding must keep its own arrow location"
        );
        let second = findings.get(1).expect("second finding must exist");
        assert_eq!(second.rule_id().as_str(), "FUNC_EXPECT_USED");
        assert!(
            !second.location().is_span(),
            "header without its own arrow must not borrow the earlier location: {:?}",
            second.location()
        );
        assert_eq!(second.location().span_file(), None);
    }

    #[test]
    fn successful_run_without_findings_is_clean() {
        let target = current_target_project().expect("test target project must resolve");
        let output = mock_output(0, b"", b"").expect("mock output must build");
        let outcome = success_outcome(&target, &output);
        assert!(matches!(outcome, LaneOutcome::Clean { .. }), "got {outcome:?}");
    }

    #[test]
    fn quoted_path_must_name_the_expected_library() {
        let dir = std::env::temp_dir().join(format!(
            "titania-dylint-quoted-{}-{}",
            std::process::id(),
            line!()
        ));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(dir.join("sub")).expect("create dir");
        let lib = dir.join("libtitania_dylint.so");
        std::fs::write(&lib, b"").expect("write lib");
        let indirect = dir.join("sub").join("..").join("libtitania_dylint.so");
        let canonical = std::fs::canonicalize(&lib).expect("canonical lib");
        let names_canonical =
            quoted_path_names_expected_lib(canonical.to_str().expect("utf-8 path"), &indirect);
        let names_forged =
            quoted_path_names_expected_lib("/forged/libtitania_dylint.so", &indirect);
        drop(std::fs::remove_dir_all(&dir));
        assert!(names_canonical);
        assert!(!names_forged);
    }

    #[test]
    fn blank_lines_end_a_diagnostic_block() {
        assert!(!continues_diagnostic_block(""));
        assert!(!continues_diagnostic_block("   "));
        assert!(continues_diagnostic_block("  --> src/lib.rs:7:1"));
    }

    #[test]
    fn absolute_output_paths_become_workspace_relative() {
        let root = Path::new("/workspace");
        assert_eq!(relative_output_path(root, "/workspace/src/lib.rs"), "src/lib.rs");
        assert_eq!(relative_output_path(root, "src/lib.rs"), "src/lib.rs");
        assert_eq!(relative_output_path(root, "/elsewhere/lib.rs"), "/elsewhere/lib.rs");
    }

    #[test]
    fn colon_locations_need_a_path_a_line_and_a_column() {
        let target = current_target_project().expect("test target project must resolve");
        assert!(parse_colon_location(&target, "src/lib.rs:4:2").is_some());
        assert!(parse_colon_location(&target, " :4:2").is_none());
        assert!(parse_colon_location(&target, "src/lib.rs:0:2").is_none());
        assert!(parse_colon_location(&target, "src/lib.rs:4:0").is_none());
    }
}
