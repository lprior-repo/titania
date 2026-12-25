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
        let known = titania_core::catalog_rows().iter().any(|row| row.rule_id == rule);
        (known && rule.starts_with("INTEGRITY_") && !subject.is_empty())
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
        let base = std::env::var(BASE_ENV).ok().filter(|text| !text.is_empty());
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
    let whole_tree = scan_files(target.as_std_path(), files)?;
    let changed = match resolve_base(target, trust.base.as_deref())? {
        Base::Known(commit) => review_since(target, &commit, files)?,
        Base::Unknown => Vec::new(),
        Base::Unusable(reason) => vec![Violation::new(Rule::BaseUnusable, "", 0, reason)],
    };
    whole_tree
        .iter()
        .chain(&changed)
        .try_for_each(|violation| push_violation(violation, trust, report))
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
        git(target, &["merge-base", "HEAD", branch]).ok().map(|text| text.trim().to_owned())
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
    let files = changed_files(target, base)?;
    let changes = files.iter().map(ChangedFile::as_change).collect::<Vec<_>>();
    let unchanged = unchanged_files(target.as_std_path(), sources, &files)?;
    let unchanged = unchanged.iter().map(ChangedFile::as_change).collect::<Vec<_>>();
    let special = files.iter().filter(|file| !REGULAR_MODES.contains(&file.mode.as_str()));
    Ok(special
        .map(|file| {
            let message =
                "links and submodules can point the checks at other code; commit the file itself";
            Violation::new(Rule::SpecialFile, &file.path, 0, message)
        })
        .chain(titania_integrity::review(&changes, &unchanged))
        .collect())
}

fn unchanged_files(
    root: &Path,
    sources: &[PathBuf],
    changed: &[ChangedFile],
) -> Result<Vec<ChangedFile>, ChangeScanError> {
    let changed = changed.iter().map(|file| file.path.as_str()).collect::<HashSet<_>>();
    sources
        .iter()
        .map(|file| file.strip_prefix(root).map_or(file.as_path(), |path| path))
        .filter(|file| !changed.contains(file.to_string_lossy().as_ref()))
        .map(|file| {
            let text = read(&root.join(file))?;
            let path = file.to_string_lossy().into_owned();
            let mode = String::from("100644");
            Ok(ChangedFile { path, mode, before: Some(text.clone()), after: Some(text) })
        })
        .collect()
}

fn changed_files(target: &TargetProject, base: &str) -> Result<Vec<ChangedFile>, ChangeScanError> {
    let raw = git(
        target,
        &[
            "diff",
            "--raw",
            "-z",
            "--no-abbrev",
            "--no-renames",
            "--relative",
            "--no-ext-diff",
            base,
            "--",
        ],
    )?;
    let untracked = git(target, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    let new = untracked.split('\0').filter(|path| !path.is_empty()).map(|path| RawChange {
        path: path.to_owned(),
        old_blob: None,
        mode: String::from("100644"),
    });
    parse_raw(&raw)?.into_iter().chain(new).map(|change| load(target, change)).collect()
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

fn load(target: &TargetProject, change: RawChange) -> Result<ChangedFile, ChangeScanError> {
    let before =
        change.old_blob.map(|blob| git(target, &["cat-file", "blob", &blob])).transpose()?;
    let after = read_regular(&target.as_std_path().join(&change.path))?;
    Ok(ChangedFile { path: change.path, mode: change.mode, before, after })
}

fn read_regular(path: &Path) -> Result<Option<String>, ChangeScanError> {
    if !std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file()) {
        return Ok(None);
    }
    read(path).map(Some)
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
