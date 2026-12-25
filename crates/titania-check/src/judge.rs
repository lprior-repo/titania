use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    time::Duration,
};

use titania_core::{
    Digest, Finding, GateScope, Lane, LaneFailure, LaneOutcome, Location, RepairHint, RuleId,
};
use titania_integrity::Rule;
use titania_lanes::{
    CommandBudget, CommandIn,
    change_scan::{APPROVE_ENV, Approval, BASE_ENV, Trust},
};

use crate::{
    aggregate::{self, ReportJson, ReportStatus},
    args::JudgeOptions,
};

const JUDGE_TOOL: &str = "titania-judge";
const WORKER_COMMAND: &str = "judge-worker";
const LIST_ARGS: &[&str] =
    &["test", "--workspace", "--all-features", "--frozen", "--no-fail-fast", "--", "--list"];
const LIST_TIMEOUT: Duration = Duration::from_secs(3600);
const LIST_BYTES: usize = 64 * 1024 * 1024;
const FULL_ID_LENGTHS: &[usize] = &[40, 64];

#[derive(Debug)]
pub(crate) enum JudgeError {
    Input(String),
    Internal(String),
}

impl From<io::Error> for JudgeError {
    fn from(error: io::Error) -> Self {
        Self::Internal(error.to_string())
    }
}

pub(crate) fn run(options: &JudgeOptions, cwd: &Path) -> Result<Output, JudgeError> {
    check_commit_id(&options.base)?;
    options.approvals.iter().try_for_each(|text| check_approval(text))?;
    let head = resolve(cwd, &options.head)?;
    require_ancestor(cwd, &options.base, &head)?;
    let prefix = git_text(cwd, &["rev-parse", "--show-prefix"])?;
    let repository = git_text(cwd, &["rev-parse", "--absolute-git-dir"])?;
    let private = tempfile::Builder::new().prefix("titania-judge-").tempdir()?;
    let roots = [("head", head.as_str()), ("base", options.base.as_str())].map(|(name, commit)| {
        let checkout = private.path().join(name);
        copy_commit(Path::new(&repository), commit, &checkout)?;
        Ok::<_, JudgeError>(checkout.join(&prefix))
    });
    let [head_root, base_root] = roots;
    run_worker(options, &head_root?, &base_root?)
}

fn check_commit_id(base: &str) -> Result<(), JudgeError> {
    let full = FULL_ID_LENGTHS.contains(&base.len()) && base.chars().all(|c| c.is_ascii_hexdigit());
    if full {
        return Ok(());
    }
    Err(JudgeError::Input(format!(
        "--base must be a full commit id, because a branch or tag name can be moved; got {base:?}"
    )))
}

fn check_approval(text: &str) -> Result<(), JudgeError> {
    Approval::parse(text).map(|_| ()).ok_or_else(|| {
        JudgeError::Input(format!("--approve needs INTEGRITY_RULE:path, got {text:?}"))
    })
}

fn resolve(cwd: &Path, revision: &str) -> Result<String, JudgeError> {
    let commit = format!("{revision}^{{commit}}");
    git_text(cwd, &["rev-parse", "--verify", "--end-of-options", &commit])
}

fn require_ancestor(cwd: &Path, base: &str, head: &str) -> Result<(), JudgeError> {
    let bounds = git_text(cwd, &["merge-base", base, head])?;
    if bounds == base {
        return Ok(());
    }
    Err(JudgeError::Input(format!("{head} is not built on the trusted commit {base}; rebase it")))
}

fn copy_commit(repository: &Path, commit: &str, checkout: &Path) -> Result<(), JudgeError> {
    std::fs::create_dir(checkout)?;
    let source = repository.display().to_string();
    drop(git_text(checkout, &["init", "--quiet", "--template="])?);
    drop(git_text(checkout, &["fetch", "--quiet", "--no-tags", &source, commit])?);
    git_text(checkout, &["checkout", "--quiet", "--detach", commit]).map(|_| ())
}

fn git_text(cwd: &Path, arguments: &[&str]) -> Result<String, JudgeError> {
    let output = Command::new("git")
        .args(arguments)
        .current_dir(cwd)
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned());
    }
    Err(JudgeError::Input(format!(
        "git {}: {}",
        arguments.join(" "),
        String::from_utf8_lossy(&output.stderr).trim()
    )))
}

fn run_worker(options: &JudgeOptions, root: &Path, base_root: &Path) -> Result<Output, JudgeError> {
    let program = std::env::current_exe()?;
    let hermetic = Command::new(&program).arg("setup-hermetic").current_dir(root).output()?;
    if !hermetic.status.success() {
        return Err(JudgeError::Internal(String::from_utf8_lossy(&hermetic.stderr).into_owned()));
    }
    let homes = root.join(".titania").join("hermetic");
    Command::new(&program)
        .args([WORKER_COMMAND, "--scope", options.scope.name(), "--base-root"])
        .arg(base_root)
        .current_dir(root)
        .env(BASE_ENV, &options.base)
        .env(APPROVE_ENV, options.approvals.join("\n"))
        .env("CARGO_HOME", homes.join("cargo-home"))
        .env("RUSTUP_HOME", homes.join("rustup-home"))
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()
        .map_err(JudgeError::from)
}

pub(crate) fn verdict(output: &Output) -> Result<ReportJson, JudgeError> {
    let json = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let expected = match output.status.code() {
        Some(0) => ReportStatus::Pass,
        Some(1) => ReportStatus::Reject,
        Some(2) => ReportStatus::PolicyError,
        Some(3) => return Err(JudgeError::Input(String::from("the checks could not start"))),
        _ => return Err(JudgeError::Internal(String::from("the checks did not finish"))),
    };
    ReportJson::from_worker(json, expected).ok_or_else(|| {
        JudgeError::Internal(String::from("the checks finished without a readable report"))
    })
}

pub(crate) fn worker(
    root: &Path,
    base_root: &Path,
    scope: GateScope,
) -> Result<ReportJson, JudgeError> {
    let checkout = Checkout::observe(root)?;
    let trusted_tests =
        if scope.lanes().contains(&Lane::Test) { list_tests(base_root)? } else { Vec::new() };
    let outcomes = scope
        .lanes()
        .iter()
        .map(|lane| Ok((*lane, checkout.outcome(*lane, &trusted_tests)?)))
        .collect::<Result<Vec<_>, JudgeError>>()?;
    aggregate::report_from_outcomes(root, scope, outcomes)
        .map_err(|error| JudgeError::Internal(error.diagnostic()))
}

struct Checkout<'a> {
    root: &'a Path,
    tracked: Vec<PathBuf>,
    digest: Digest,
}

impl<'a> Checkout<'a> {
    fn observe(root: &'a Path) -> Result<Self, JudgeError> {
        let listing = git_text(root, &["ls-files", "-z"])?;
        let tracked: Vec<PathBuf> =
            listing.split('\0').filter(|name| !name.is_empty()).map(PathBuf::from).collect();
        let digest = checkout_digest(root, &tracked)?;
        Ok(Self { root, tracked, digest })
    }

    fn outcome(&self, lane: Lane, trusted_tests: &[String]) -> Result<LaneOutcome, JudgeError> {
        let outcome = lane_with_trusted_tests(self.root, lane, trusted_tests)?;
        Ok(match checkout_digest(self.root, &self.tracked)? {
            digest if digest == self.digest => outcome,
            _ => source_mutated(lane),
        })
    }
}

fn lane_with_trusted_tests(
    root: &Path,
    lane: Lane,
    trusted_tests: &[String],
) -> Result<LaneOutcome, JudgeError> {
    let outcome = titania_lanes::run_lane::lane_outcome(lane);
    if lane == Lane::Test && outcome.is_pass() {
        return vanished_outcome(root, trusted_tests, outcome);
    }
    Ok(outcome)
}

fn source_mutated(lane: Lane) -> LaneOutcome {
    LaneOutcome::Failed {
        failure: LaneFailure::Suspicious {
            tool: String::from(JUDGE_TOOL),
            evidence: format!(
                "{}: files changed while the {} check ran; builds and tests must not rewrite the source",
                Rule::SourceMutated.id(),
                lane.file_stem()
            ),
        },
    }
}

fn vanished_outcome(
    root: &Path,
    trusted_tests: &[String],
    outcome: LaneOutcome,
) -> Result<LaneOutcome, JudgeError> {
    let current = list_tests(root)?;
    let trust = Trust::from_env();
    let rule = Rule::TestVanished.id();
    let findings = missing_tests(trusted_tests, &current)
        .into_iter()
        .filter(|name| !trust.approves(rule, name))
        .map(|name| vanished_finding(rule, name))
        .collect::<Result<Vec<_>, JudgeError>>()?;
    if findings.is_empty() {
        return Ok(outcome);
    }
    Ok(LaneOutcome::Findings { findings: findings.into_boxed_slice() })
}

fn vanished_finding(rule: &str, name: &str) -> Result<Finding, JudgeError> {
    let id = RuleId::new(rule).map_err(|error| JudgeError::Internal(error.to_string()))?;
    let message = format!("{name} runs on the trusted commit but not in this change; restore it");
    Ok(Finding::reject(Lane::Test, id, Location::workspace(), message, RepairHint::for_rule(rule)))
}

fn missing_tests<'a>(trusted: &'a [String], current: &[String]) -> Vec<&'a str> {
    let mut available = counts(current);
    trusted
        .iter()
        .filter(|name| match available.get_mut(name.as_str()) {
            Some(count) if *count > 0 => {
                *count = count.saturating_sub(1);
                false
            }
            _ => true,
        })
        .map(String::as_str)
        .collect()
}

fn counts(names: &[String]) -> HashMap<&str, usize> {
    names.iter().fold(HashMap::new(), |mut counts, name| {
        let count = counts.entry(name.as_str()).or_insert(0_usize);
        *count = count.saturating_add(1);
        counts
    })
}

fn list_tests(root: &Path) -> Result<Vec<String>, JudgeError> {
    let target = titania_lanes::target_project_from_path(root)
        .map_err(|error| JudgeError::Input(error.to_string()))?;
    let mut command = CommandIn::new(&target, "cargo").map_err(|error| command_error(&error))?;
    let budget =
        CommandBudget { timeout: LIST_TIMEOUT, max_stdout: LIST_BYTES, max_stderr: LIST_BYTES };
    let _ = command.inherit_env().args(LIST_ARGS).budget(budget);
    let output = command.run_capture_raw().map_err(|error| command_error(&error))?;
    let names = test_names(&String::from_utf8_lossy(output.stdout()));
    if output.success() || !names.is_empty() {
        return Ok(names);
    }
    Err(JudgeError::Input(format!(
        "{}: cannot list the tests in {}: {}",
        Rule::BaseUnusable.id(),
        root.display(),
        String::from_utf8_lossy(output.stderr())
    )))
}

fn command_error(error: &titania_lanes::LaneError) -> JudgeError {
    JudgeError::Internal(error.to_string())
}

fn test_names(listing: &str) -> Vec<String> {
    listing
        .lines()
        .filter_map(|line| line.strip_suffix(": test"))
        .map(|name| name.split_once(" (line ").map_or(name, |(item, _)| item).to_owned())
        .collect()
}

fn checkout_digest(root: &Path, tracked: &[PathBuf]) -> Result<Digest, JudgeError> {
    let sources = aggregate::source_tree_digest(root)
        .map_err(|error| JudgeError::Internal(error.diagnostic()))?;
    let content = tracked.iter().try_fold(sources.to_string(), |mut content, name| {
        content.extend([
            name.to_string_lossy().as_ref(),
            "\0",
            &file_digest(&root.join(name))?,
            "\0",
        ]);
        Ok::<_, io::Error>(content)
    })?;
    Ok(Digest::from_bytes(content.as_bytes()))
}

fn file_digest(path: &Path) -> io::Result<String> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => {
            std::fs::read(path).map(|bytes| Digest::from_bytes(&bytes).to_string())
        }
        Ok(metadata) if metadata.is_symlink() => {
            std::fs::read_link(path).map(|link| format!("link to {}", link.display()))
        }
        Ok(_) => Ok(String::from("other")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::from("missing")),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::{check_commit_id, missing_tests, test_names};

    fn names(text: &[&str]) -> Vec<String> {
        text.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn a_branch_name_is_not_a_trusted_commit() {
        assert!(check_commit_id("main").is_err());
        assert!(check_commit_id("2806157").is_err());
        assert!(check_commit_id("2806157d399e9e09f8e0d04cbfe084d69fdf0431").is_ok());
    }

    #[test]
    fn doc_test_line_numbers_do_not_matter() {
        let listing = "tests::adds: test\nsrc/lib.rs - total (line 9): test\nfast: benchmark\n\n";
        assert_eq!(test_names(listing), ["tests::adds", "src/lib.rs - total"]);
    }

    #[test]
    fn a_test_that_runs_in_two_crates_must_stay_in_both() {
        let trusted = names(&["works", "works", "adds"]);
        assert_eq!(missing_tests(&trusted, &names(&["adds", "works", "new"])), ["works"]);
        assert!(missing_tests(&trusted, &trusted).is_empty());
    }
}
