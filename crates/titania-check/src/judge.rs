use std::{
    collections::{BTreeSet, HashMap},
    env::consts::{DLL_PREFIX, DLL_SUFFIX},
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
const DYLINT_LIB_ENV: &str = "TITANIA_DYLINT_LIB";
const WORKER_COMMAND: &str = "judge-worker";
const GIT_SAFETY: &[&str] = &["-c", "core.fsmonitor=false", "-c", "core.hooksPath=/dev/null"];
const NEVER_COMMITTED: &[&str] = &["target", ".titania/out", ".titania/hermetic"];
const LIST_ARGS: &[&str] = &["test", "--workspace", "--frozen", "--no-fail-fast", "--", "--list"];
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
    let base = resolve(cwd, &options.base)?;
    require_ancestor(cwd, &base, &head)?;
    let prefix = git_text(cwd, &["rev-parse", "--show-prefix"])?;
    let repository = git_text(cwd, &["rev-parse", "--absolute-git-dir"])?;
    let private = tempfile::Builder::new().prefix("titania-judge-").tempdir()?;
    let roots = [("head", head.as_str()), ("base", base.as_str())].map(|(name, commit)| {
        let checkout = private.path().join(name);
        copy_commit(Path::new(&repository), commit, &checkout)?;
        Ok::<_, JudgeError>(checkout.join(&prefix))
    });
    let [head_root, base_root] = roots;
    let head_root = head_root?;
    refuse_committed_output(&head_root)?;
    run_worker(options, &head_root, &base_root?)
}

fn refuse_committed_output(root: &Path) -> Result<(), JudgeError> {
    let link = std::fs::symlink_metadata(root.join(".titania")).is_ok_and(|data| data.is_symlink());
    let planted = NEVER_COMMITTED
        .iter()
        .find(|folder| std::fs::symlink_metadata(root.join(folder)).is_ok())
        .or_else(|| link.then_some(&".titania"));
    planted.map_or(Ok(()), |folder| {
        Err(JudgeError::Input(format!(
            "{}: the commit contains {folder}, which only the checks may create; remove it",
            Rule::HiddenSource.id()
        )))
    })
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
    let mut command = Command::new("git");
    std::env::vars_os()
        .map(|(name, _)| name)
        .filter(|name| name.to_string_lossy().starts_with("GIT_"))
        .for_each(|name| {
            let _ = command.env_remove(name);
        });
    let output = command
        .args(GIT_SAFETY)
        .args(arguments)
        .current_dir(cwd)
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .stdin(Stdio::null())
        .output()?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).trim_end_matches('\n').to_owned());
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
    let own_library = program.with_file_name(format!("{DLL_PREFIX}titania_dylint{DLL_SUFFIX}"));
    Command::new(&program)
        .args([WORKER_COMMAND, "--scope", options.scope.name(), "--base-root"])
        .arg(base_root)
        .current_dir(root)
        .env(BASE_ENV, &options.base)
        .env(APPROVE_ENV, options.approvals.join("\n"))
        .env("CARGO_HOME", homes.join("cargo-home"))
        .env("RUSTUP_HOME", homes.join("rustup-home"))
        .envs(own_library.is_file().then_some((DYLINT_LIB_ENV, own_library)))
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()
        .map_err(JudgeError::from)
}

pub(crate) fn verdict(output: &Output, scope: GateScope) -> Result<ReportJson, JudgeError> {
    let json = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let expected = match output.status.code() {
        Some(0) => ReportStatus::Pass,
        Some(1) => ReportStatus::Reject,
        Some(2) => ReportStatus::PolicyError,
        Some(3) => return Err(JudgeError::Input(String::from("the checks could not start"))),
        _ => return Err(JudgeError::Internal(String::from("the checks did not finish"))),
    };
    ReportJson::from_worker(json, expected, scope).ok_or_else(|| {
        JudgeError::Internal(String::from("the checks finished without a complete report"))
    })
}

pub(crate) fn worker(
    root: &Path,
    base_root: &Path,
    scope: GateScope,
) -> Result<ReportJson, JudgeError> {
    let checkout = Checkout::observe(root)?;
    let trusted_tests =
        if scope.lanes().contains(&Lane::Test) { Some(list_tests(base_root)?) } else { None };
    let (reading, running): (Vec<Lane>, Vec<Lane>) =
        scope.lanes().iter().partition(|lane| !runs_checked_code(**lane));
    let mut outcomes = reading
        .into_iter()
        .chain(running)
        .map(|lane| Ok((lane, checkout.outcome(lane, trusted_tests.as_ref())?)))
        .collect::<Result<HashMap<_, _>, JudgeError>>()?;
    let ordered =
        scope.lanes().iter().filter_map(|lane| outcomes.remove_entry(lane)).collect::<Vec<_>>();
    aggregate::report_from_outcomes(root, scope, ordered)
        .map_err(|error| JudgeError::Internal(error.diagnostic()))
}

const fn runs_checked_code(lane: Lane) -> bool {
    !matches!(lane, Lane::Fmt | Lane::AstGrep | Lane::PolicyScan | Lane::PanicScan | Lane::Deny)
}

type FileState = (PathBuf, String);

struct Checkout<'a> {
    root: &'a Path,
    top: PathBuf,
    tracked: Vec<PathBuf>,
    files: Vec<FileState>,
}

impl<'a> Checkout<'a> {
    fn observe(root: &'a Path) -> Result<Self, JudgeError> {
        let top = PathBuf::from(git_text(root, &["rev-parse", "--show-toplevel"])?);
        let listing = git_text(&top, &["ls-files", "-z"])?;
        let names = listing.split('\0').filter(|name| !name.is_empty());
        let tracked = names.map(|name| top.join(name)).collect::<Vec<_>>();
        let files = file_states(&top, &tracked)?;
        Ok(Self { root, top, tracked, files })
    }

    fn outcome(&self, lane: Lane, trusted: Option<&Listing>) -> Result<LaneOutcome, JudgeError> {
        let outcome = self.unless_changed(lane, titania_lanes::run_lane::lane_outcome(lane))?;
        let ran_tests = lane == Lane::Test && outcome.is_pass();
        match trusted {
            Some(trusted) if ran_tests => self.with_every_test(trusted, outcome),
            _ => Ok(outcome),
        }
    }

    fn with_every_test(
        &self,
        trusted: &Listing,
        outcome: LaneOutcome,
    ) -> Result<LaneOutcome, JudgeError> {
        self.unless_changed(Lane::Test, vanished_outcome(self.root, trusted, outcome)?)
    }

    fn unless_changed(&self, lane: Lane, outcome: LaneOutcome) -> Result<LaneOutcome, JudgeError> {
        let changed = first_difference(&self.files, &file_states(&self.top, &self.tracked)?);
        Ok(changed.map_or(outcome, |path| source_mutated(&self.top, lane, &path)))
    }
}

fn file_states(top: &Path, tracked: &[PathBuf]) -> Result<Vec<FileState>, JudgeError> {
    let present = steering_files(top)?;
    let names = tracked.iter().chain(&present).collect::<BTreeSet<_>>();
    names
        .into_iter()
        .map(|path| Ok((path.clone(), file_digest(path)?)))
        .collect::<io::Result<_>>()
        .map_err(JudgeError::from)
}

fn steering_files(top: &Path) -> Result<Vec<PathBuf>, JudgeError> {
    let mut pending = vec![top.to_path_buf()];
    let mut found = Vec::new();
    while let Some(folder) = pending.pop() {
        let entries = std::fs::read_dir(&folder)?.collect::<io::Result<Vec<_>>>()?;
        let (folders, files): (Vec<_>, Vec<_>) = entries
            .into_iter()
            .map(|entry| entry.path())
            .partition(|path| path.is_dir() && !path.is_symlink());
        pending.extend(folders.into_iter().filter(|path| !is_check_output(top, path)));
        found.extend(files.into_iter().filter(|path| steers_a_check(path)));
    }
    Ok(found)
}

fn is_check_output(top: &Path, path: &Path) -> bool {
    let inner = path.strip_prefix(top).map_or(path, |inner| inner);
    let below_source = inner.components().any(|part| part.as_os_str() == "src");
    path.ends_with(".git")
        || (!below_source && NEVER_COMMITTED.iter().any(|folder| path.ends_with(folder)))
}

fn steers_a_check(path: &Path) -> bool {
    let named = path.file_name().is_some_and(|name| name == "config" || name == "rust-toolchain");
    named || path.extension().is_some_and(|ending| ending == "rs" || ending == "toml")
}

fn first_difference(before: &[FileState], after: &[FileState]) -> Option<PathBuf> {
    let before = before.iter().collect::<BTreeSet<_>>();
    let after = after.iter().collect::<BTreeSet<_>>();
    before.symmetric_difference(&after).next().map(|(path, _)| path.clone())
}

fn source_mutated(root: &Path, lane: Lane, path: &Path) -> LaneOutcome {
    let name = path.strip_prefix(root).map_or(path, |relative| relative);
    LaneOutcome::Failed {
        failure: LaneFailure::Suspicious {
            tool: String::from(JUDGE_TOOL),
            evidence: format!(
                "{}: {} changed while the {} check ran; builds and tests must not rewrite the source",
                Rule::SourceMutated.id(),
                name.display(),
                lane.file_stem()
            ),
        },
    }
}

fn vanished_outcome(
    root: &Path,
    trusted: &Listing,
    outcome: LaneOutcome,
) -> Result<LaneOutcome, JudgeError> {
    let current = list_tests(root)?;
    let trust = Trust::from_env();
    let rule = Rule::TestVanished.id();
    let (trusted, current) = comparable(trusted, &current);
    let findings = missing_tests(trusted, current)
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

#[derive(Debug, Default)]
struct Listing {
    names: Vec<String>,
    with_program: Option<Vec<String>>,
}

fn comparable<'a>(trusted: &'a Listing, current: &'a Listing) -> (&'a [String], &'a [String]) {
    match (&trusted.with_program, &current.with_program) {
        (Some(trusted), Some(current)) => (trusted, current),
        _ => (&trusted.names, &current.names),
    }
}

fn list_tests(root: &Path) -> Result<Listing, JudgeError> {
    let target = titania_lanes::target_project_from_path(root)
        .map_err(|error| JudgeError::Input(error.to_string()))?;
    let mut command = CommandIn::new(&target, "cargo").map_err(|error| command_error(&error))?;
    let budget =
        CommandBudget { timeout: LIST_TIMEOUT, max_stdout: LIST_BYTES, max_stderr: LIST_BYTES };
    let _ = command.inherit_env().args(LIST_ARGS).budget(budget);
    let output = command.run_capture_raw().map_err(|error| command_error(&error))?;
    let messages = String::from_utf8_lossy(output.stderr());
    if output.success() {
        return Ok(parse_listing(&String::from_utf8_lossy(output.stdout()), &messages));
    }
    Err(JudgeError::Input(format!(
        "{}: cannot list the tests in {}: {messages}",
        Rule::BaseUnusable.id(),
        root.display()
    )))
}

fn parse_listing(listing: &str, messages: &str) -> Listing {
    let programs = messages.lines().filter_map(program_name).collect::<Vec<_>>();
    let mut blocks = vec![Vec::new()];
    listing.lines().for_each(|line| record_line(line, &mut blocks));
    let _unfinished = blocks.pop();
    let names = blocks.iter().flatten().cloned().collect();
    let with_program = (programs.len() == blocks.len()).then(|| {
        let pairs = programs.iter().zip(&blocks);
        pairs
            .flat_map(|(program, tests)| tests.iter().map(move |t| format!("{program}: {t}")))
            .collect()
    });
    Listing { names, with_program }
}

fn record_line(line: &str, blocks: &mut Vec<Vec<String>>) {
    let test = line
        .strip_suffix(": test")
        .map(|name| name.split_once(" (line ").map_or(name, |(item, _)| item).to_owned());
    if let Some(block) = blocks.last_mut() {
        block.extend(test);
    }
    if is_block_end(line) {
        blocks.push(Vec::new());
    }
}

fn is_block_end(line: &str) -> bool {
    line.split_once(", ").is_some_and(|(tests, benchmarks)| {
        is_count(tests, "test") && is_count(benchmarks, "benchmark")
    })
}

fn is_count(text: &str, unit: &str) -> bool {
    let Some((count, word)) = text.split_once(' ') else { return false };
    count.parse::<u32>().is_ok() && word.trim_end_matches('s') == unit
}

fn program_name(line: &str) -> Option<String> {
    let line = line.trim_start();
    if let Some(krate) = line.strip_prefix("Doc-tests ") {
        return Some(format!("doc {krate}"));
    }
    let (source, binary) = line.strip_prefix("Running ")?.rsplit_once(" (")?;
    let stem = Path::new(binary.trim_end_matches(')')).file_stem()?.to_str()?;
    let name = stem.rsplit_once('-').map_or(stem, |(name, _)| name);
    Some(format!("{name} {}", source.trim_start_matches("unittests ")))
}

fn command_error(error: &titania_lanes::LaneError) -> JudgeError {
    JudgeError::Internal(error.to_string())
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
    use super::{check_approval, check_commit_id, missing_tests, parse_listing};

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
    fn tests_are_named_by_the_program_that_runs_them() {
        let messages = "   Compiling cart v0.1.0\n     Running unittests src/lib.rs (target/debug/deps/cart-0a1b)\n     Running tests/total.rs (target/debug/deps/total-9f)\n   Doc-tests cart\n";
        let listing = "tests::adds: test\n\n1 test, 0 benchmarks\nadds: test\nfast: benchmark\n\n1 test, 1 benchmark\nsrc/lib.rs - total (line 9): test\n\n1 test, 0 benchmarks\n";
        let parsed = parse_listing(listing, messages);
        assert_eq!(parsed.names, ["tests::adds", "adds", "src/lib.rs - total"]);
        assert_eq!(
            parsed.with_program,
            Some(names(&[
                "cart src/lib.rs: tests::adds",
                "total tests/total.rs: adds",
                "doc cart: src/lib.rs - total",
            ]))
        );
        assert_eq!(parse_listing(listing, "").with_program, None);
    }

    #[test]
    fn one_approval_cannot_carry_a_second_one() {
        assert!(check_approval("INTEGRITY_TEST_VANISHED:a").is_ok());
        assert!(check_approval("INTEGRITY_TEST_VANISHED:a\nINTEGRITY_TEST_VANISHED:b").is_err());
    }

    #[test]
    fn a_test_that_runs_in_two_crates_must_stay_in_both() {
        let trusted = names(&["works", "works", "adds"]);
        assert_eq!(missing_tests(&trusted, &names(&["adds", "works", "new"])), ["works"]);
        assert!(missing_tests(&trusted, &trusted).is_empty());
    }
}
