use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use thiserror::Error;
use titania_core::TargetProject;
use titania_integrity::{Change, Rule, Violation};

use crate::{CommandBudget, CommandIn, Finding, LaneError, LaneReport, RuleId, RuleIdError};

pub const BASE_ENV: &str = "TITANIA_BASE";
pub const APPROVE_ENV: &str = "TITANIA_APPROVE";

const DEFAULT_BRANCHES: &[&str] = &["origin/HEAD", "origin/main", "origin/master"];
const MAX_GIT_OUTPUT: usize = 64 * 1024 * 1024;
const DIFF_ARGS: &[&str] =
    &["diff", "--raw", "-z", "--no-abbrev", "--no-renames", "--no-relative", "--no-ext-diff"];
const REVIEWED_ENDINGS: &[&str] = &[".rs", ".toml"];
const BUILD_OUTPUT: &[&str] = &["target/", ".titania/out/", ".titania/hermetic/"];
const REGULAR_MODES: &[&str] = &["100644", "100755", "000000"];

#[derive(Debug, Error)]
pub enum ChangeScanError {
    #[error(transparent)]
    Command(#[from] LaneError),
    #[error(transparent)]
    RuleId(#[from] RuleIdError),
    #[error("git {arguments} failed: {message}")]
    Git { arguments: String, message: String },
    #[error("git printed a change that cannot be read: {record}")]
    Record { record: String },
    #[error("cannot read {path}: {source}")]
    Read {
        path: String,
        #[source]
        source: std::io::Error,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    rule: String,
    subject: String,
}

impl Approval {
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let (rule, subject) = text.trim().split_once(':')?;
        let one_line = !subject.contains(['\n', '\r']);
        let known = titania_core::catalog_rows().iter().any(|row| row.rule_id == rule);
        (known && one_line && rule.starts_with("INTEGRITY_") && !subject.is_empty())
            .then(|| Self { rule: rule.to_owned(), subject: subject.to_owned() })
    }

    #[must_use]
    pub fn parse_list(text: &str) -> Vec<Self> {
        text.split('\n').filter_map(Self::parse).collect()
    }

    #[must_use]
    pub fn covers(&self, rule: &str, subject: &str) -> bool {
        self.rule == rule && self.subject == subject
    }
}

#[derive(Debug)]
struct ChangedFile {
    path: String,
    mode: String,
    before: Option<String>,
    after: Option<String>,
}

impl ChangedFile {
    fn as_change(&self) -> Change<'_> {
        Change { path: &self.path, before: self.before.as_deref(), after: self.after.as_deref() }
    }
}

#[derive(Debug)]
struct RawChange {
    path: String,
    old_blob: Option<String>,
    mode: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Trust {
    base: Option<String>,
    approvals: Vec<Approval>,
}

impl Trust {
    #[must_use]
    pub const fn new(base: Option<String>, approvals: Vec<Approval>) -> Self {
        Self { base, approvals }
    }

    #[must_use]
    pub fn from_env() -> Self {
        let base =
            std::env::var(BASE_ENV).map_or(None, |text| Some(text).filter(|text| !text.is_empty()));
        let approvals = std::env::var(APPROVE_ENV)
            .map_or_else(|_| Vec::new(), |text| Approval::parse_list(&text));
        Self { base, approvals }
    }

    #[must_use]
    pub fn approves(&self, rule: &str, subject: &str) -> bool {
        self.approvals.iter().any(|approval| approval.covers(rule, subject))
    }
}

pub fn scan(
    target: &TargetProject,
    files: &[PathBuf],
    trust: &Trust,
    report: &mut LaneReport,
) -> Result<(), ChangeScanError> {
    let found = match resolve_base(target, trust.base.as_deref())? {
        Base::Known(commit) => review_since(target, &commit, files)?,
        Base::Unknown => scan_files(target.as_std_path(), files)?,
        Base::Unusable(reason) => vec![Violation::new(Rule::BaseUnusable, "", 0, reason)],
    };
    found.iter().try_for_each(|violation| push_violation(violation, trust, report))
}

#[derive(Debug, PartialEq, Eq)]
enum Base {
    Known(String),
    Unknown,
    Unusable(String),
}

fn resolve_base(target: &TargetProject, requested: Option<&str>) -> Result<Base, ChangeScanError> {
    if let Some(commit) = requested {
        return Ok(commit_id(target, commit)?.map_or_else(
            || Base::Unusable(format!("the trusted commit {commit} is not in this repository")),
            Base::Known,
        ));
    }
    let branch = DEFAULT_BRANCHES.iter().find_map(|branch| {
        git(target, &["merge-base", "HEAD", branch])
            .map_or(None, |text| Some(text.trim().to_owned()))
    });
    Ok(branch.map_or(Base::Unknown, Base::Known))
}

fn commit_id(target: &TargetProject, revision: &str) -> Result<Option<String>, ChangeScanError> {
    let commit = format!("{revision}^{{commit}}");
    match git(target, &["rev-parse", "--verify", "--quiet", "--end-of-options", &commit]) {
        Ok(text) => Ok(Some(text.trim().to_owned())),
        Err(ChangeScanError::Git { .. }) => Ok(None),
        Err(error) => Err(error),
    }
}

fn review_since(
    target: &TargetProject,
    base: &str,
    sources: &[PathBuf],
) -> Result<Vec<Violation>, ChangeScanError> {
    let repository = Repository::of(target)?;
    let files = changed_files(target, &repository, base)?;
    let changes = files.iter().map(ChangedFile::as_change).collect::<Vec<_>>();
    let sources = sources.iter().map(|file| target.as_std_path().join(file)).collect::<Vec<_>>();
    let unchanged = unchanged_files(&repository, &sources, &files)?;
    let unchanged = unchanged.iter().map(ChangedFile::as_change).collect::<Vec<_>>();
    Ok(files
        .iter()
        .filter_map(|file| misplaced(file, &repository.prefix))
        .chain(changes.iter().flat_map(titania_integrity::scan_change))
        .chain(titania_integrity::review(&changes, &unchanged))
        .collect())
}

#[derive(Debug)]
struct Repository {
    top: PathBuf,
    prefix: String,
}

impl Repository {
    fn of(target: &TargetProject) -> Result<Self, ChangeScanError> {
        let top = PathBuf::from(git(target, &["rev-parse", "--show-toplevel"])?.trim_end());
        let prefix = git(target, &["rev-parse", "--show-prefix"])?.trim_end().to_owned();
        Ok(Self { top, prefix })
    }

    fn owns(&self, untracked: &str) -> bool {
        let output = untracked.strip_prefix(&self.prefix).is_some_and(is_build_output);
        !untracked.is_empty() && !output
    }
}

fn misplaced(file: &ChangedFile, workspace: &str) -> Option<Violation> {
    if !REGULAR_MODES.contains(&file.mode.as_str()) {
        let message =
            "links and submodules can point the checks at other code; commit the file itself";
        return Some(Violation::new(Rule::SpecialFile, &file.path, 0, message));
    }
    let inner = file.path.strip_prefix(workspace);
    if inner.is_some_and(is_build_output) {
        let message = "build output and check results must not be committed; remove the file";
        return Some(Violation::new(Rule::HiddenSource, &file.path, 0, message));
    }
    let outside = inner.is_none() && file.after.is_some() && is_reviewed(&file.path);
    outside.then(|| {
        let message = "this code is outside the workspace that is being checked, so Clippy and the tests may never see it; judge its own workspace too, then approve it here";
        Violation::new(Rule::HiddenSource, &file.path, 0, message)
    })
}

fn is_build_output(path: &str) -> bool {
    BUILD_OUTPUT.iter().any(|folder| path.starts_with(folder))
}

fn is_reviewed(path: &str) -> bool {
    REVIEWED_ENDINGS.iter().any(|ending| path.ends_with(ending))
}

fn unchanged_files(
    repository: &Repository,
    sources: &[PathBuf],
    changed: &[ChangedFile],
) -> Result<Vec<ChangedFile>, ChangeScanError> {
    let changed = changed.iter().map(|file| file.path.as_str()).collect::<HashSet<_>>();
    sources
        .iter()
        .map(|file| file.strip_prefix(&repository.top).map_or(file.as_path(), |path| path))
        .filter(|file| !changed.contains(file.to_string_lossy().as_ref()))
        .map(|file| {
            let text = read(&repository.top.join(file))?;
            let path = file.to_string_lossy().into_owned();
            let mode = String::from("100644");
            Ok(ChangedFile { path, mode, before: Some(text.clone()), after: Some(text) })
        })
        .collect()
}

fn changed_files(
    target: &TargetProject,
    repository: &Repository,
    base: &str,
) -> Result<Vec<ChangedFile>, ChangeScanError> {
    let raw = git(target, &[DIFF_ARGS, &[base, "--"]].concat())?;
    let untracked =
        git(target, &["ls-files", "--others", "--exclude-standard", "--full-name", "-z", ":/"])?;
    let new = untracked.split('\0').filter(|path| repository.owns(path)).map(|path| RawChange {
        path: path.to_owned(),
        old_blob: None,
        mode: untracked_mode(&repository.top.join(path)),
    });
    parse_raw(&raw)?
        .into_iter()
        .chain(new)
        .map(|change| load(target, &repository.top, change))
        .collect()
}

fn untracked_mode(path: &Path) -> String {
    let link = std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_symlink());
    String::from(if link { "120000" } else { "100644" })
}

fn parse_raw(raw: &str) -> Result<Vec<RawChange>, ChangeScanError> {
    let fields = raw.split('\0').filter(|field| !field.is_empty()).collect::<Vec<_>>();
    fields
        .chunks(2)
        .map(|pair| match pair {
            [record, path] => parse_record(record, path),
            _ => Err(ChangeScanError::Record { record: pair.concat() }),
        })
        .collect()
}

fn parse_record(record: &str, path: &str) -> Result<RawChange, ChangeScanError> {
    let columns = record.trim_start_matches(':').split(' ').collect::<Vec<_>>();
    let [_, mode, old_blob, _, _] = columns.as_slice() else {
        return Err(ChangeScanError::Record { record: record.to_owned() });
    };
    let existed = old_blob.chars().any(|digit| digit != '0');
    Ok(RawChange {
        path: path.to_owned(),
        old_blob: existed.then(|| (*old_blob).to_owned()),
        mode: (*mode).to_owned(),
    })
}

fn load(
    target: &TargetProject,
    top: &Path,
    change: RawChange,
) -> Result<ChangedFile, ChangeScanError> {
    let new_data = change.old_blob.is_none() && !is_reviewed(&change.path);
    let before =
        change.old_blob.map(|blob| git(target, &["cat-file", "blob", &blob])).transpose()?;
    let after = if new_data { Some(String::new()) } else { read_regular(&top.join(&change.path))? };
    Ok(ChangedFile { path: change.path, mode: change.mode, before, after })
}

fn read_regular(path: &Path) -> Result<Option<String>, ChangeScanError> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => read(path).map(Some),
        Ok(_) => Ok(None),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(ChangeScanError::Read { path: path.display().to_string(), source }),
    }
}

fn read(path: &Path) -> Result<String, ChangeScanError> {
    std::fs::read(path)
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .map_err(|source| ChangeScanError::Read { path: path.display().to_string(), source })
}

fn scan_files(root: &Path, files: &[PathBuf]) -> Result<Vec<Violation>, ChangeScanError> {
    files.iter().try_fold(Vec::new(), |mut found, file| {
        let relative = file.strip_prefix(root).map_or(file.as_path(), |path| path);
        let source = read(&root.join(relative))?;
        found.extend(titania_integrity::scan_file(&relative.to_string_lossy(), &source));
        Ok(found)
    })
}

fn push_violation(
    violation: &Violation,
    trust: &Trust,
    report: &mut LaneReport,
) -> Result<(), ChangeScanError> {
    let rule = violation.rule.id();
    let approved = trust.approves(rule, &violation.path);
    let prefix = if approved { "approved: " } else { "" };
    let message = format!("{prefix}{}: {}", violation.path, violation.message);
    let finding = Finding::new(RuleId::new(rule)?, violation.path.clone(), violation.line, message)
        .with_informational(approved || violation.rule.is_informational());
    report.push(finding);
    Ok(())
}

fn git(target: &TargetProject, arguments: &[&str]) -> Result<String, ChangeScanError> {
    let arguments = arguments.iter().map(|argument| (*argument).to_owned()).collect::<Vec<_>>();
    let mut command = CommandIn::new(target, "git")?;
    let budget = CommandBudget { max_stdout: MAX_GIT_OUTPUT, ..CommandBudget::default() };
    let _ = command
        .inherit_env()
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .args_strings(&arguments)
        .budget(budget);
    let output = command.run_capture_raw()?;
    if output.success() {
        return Ok(String::from_utf8_lossy(output.stdout()).into_owned());
    }
    Err(ChangeScanError::Git {
        arguments: arguments.join(" "),
        message: String::from_utf8_lossy(output.stderr()).trim().to_owned(),
    })
}
