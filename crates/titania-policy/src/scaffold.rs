use titania_core::{RuleId, WorkspacePath};
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, value};

use crate::{ExceptionError, add_days_iso, parse_exceptions};

#[derive(Debug, Clone, Copy)]
pub struct ExceptionDraft<'a> {
    pub rule_id: &'a str,
    pub path: &'a str,
    pub owner: &'a str,
    pub reason: &'a str,
    pub review: &'a str,
    pub days: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScaffoldError {
    InvalidRuleId(String),
    InvalidPath(String),
    EmptyField(&'static str),
    InvalidDate(String),
    Validation(ExceptionError),
}

impl std::fmt::Display for ScaffoldError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidRuleId(val) => write!(f, "invalid rule_id '{val}'"),
            Self::InvalidPath(val) => write!(f, "invalid workspace path '{val}'"),
            Self::EmptyField(field) => write!(f, "field '{field}' must not be empty"),
            Self::InvalidDate(date) => write!(f, "cannot compute expiry date from '{date}'"),
            Self::Validation(err) => write!(f, "generated exception failed validation: {err:?}"),
        }
    }
}

impl std::error::Error for ScaffoldError {}

pub fn build_exception_toml(
    draft: &ExceptionDraft<'_>,
    today: &str,
) -> Result<String, ScaffoldError> {
    let rule = RuleId::new(draft.rule_id)
        .map_err(|_err| ScaffoldError::InvalidRuleId(draft.rule_id.to_owned()))?;
    let path = WorkspacePath::new(draft.path)
        .map_err(|_err| ScaffoldError::InvalidPath(draft.path.to_owned()))?;
    validate_non_empty("owner", draft.owner)?;
    validate_non_empty("reason", draft.reason)?;
    validate_non_empty("review", draft.review)?;
    let expires_on = add_days_iso(today, draft.days)
        .ok_or_else(|| ScaffoldError::InvalidDate(today.to_owned()))?;

    let mut table = Table::new();
    drop(table.insert("rule_id", value(rule.as_str())));
    drop(table.insert("path", value(path.as_str())));
    drop(table.insert("owner", value(draft.owner.trim())));
    drop(table.insert("reason", value(draft.reason.trim())));
    drop(table.insert("review", value(draft.review.trim())));
    drop(table.insert("expires_on", value(expires_on)));

    let mut array = ArrayOfTables::new();
    array.push(table);
    let mut doc = DocumentMut::new();
    drop(doc.insert("exceptions", Item::ArrayOfTables(array)));
    let rendered = doc.to_string();
    let _parsed = parse_exceptions(&rendered, today).map_err(ScaffoldError::Validation)?;
    Ok(rendered)
}

fn validate_non_empty(field: &'static str, raw: &str) -> Result<(), ScaffoldError> {
    if raw.trim().is_empty() {
        return Err(ScaffoldError::EmptyField(field));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppendExceptionError {
    ExistingFile(ExceptionError),
    CombinedFile(ExceptionError),
}

impl AppendExceptionError {
    #[must_use]
    pub const fn exception_error(&self) -> &ExceptionError {
        match self {
            Self::ExistingFile(error) | Self::CombinedFile(error) => error,
        }
    }

    const fn context(&self) -> &'static str {
        match self {
            Self::ExistingFile(_) => "existing exceptions file is invalid",
            Self::CombinedFile(_) => "exceptions file with the new entry appended is invalid",
        }
    }
}

impl std::fmt::Display for AppendExceptionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let error = self.exception_error();
        write!(f, "{}: {}: {error}", error.code(), self.context())
    }
}

impl std::error::Error for AppendExceptionError {}

pub fn append_exception_toml(
    existing: &str,
    entry: &str,
    today: &str,
) -> Result<String, AppendExceptionError> {
    let existing_entries =
        parse_exceptions(existing, today).map_err(AppendExceptionError::ExistingFile)?;
    let combined = join_exception_tables(existing, entry);
    let combined_entries =
        parse_exceptions(&combined, today).map_err(AppendExceptionError::CombinedFile)?;
    let adds_one = existing_entries.len().checked_add(1) == Some(combined_entries.len());
    adds_one.then_some(combined).ok_or_else(|| {
        AppendExceptionError::CombinedFile(ExceptionError::InvalidField {
            field: "exceptions",
            message: "the new entry must be exactly one [[exceptions]] table".into(),
        })
    })
}

fn join_exception_tables(existing: &str, entry: &str) -> String {
    if existing.trim().is_empty() {
        return entry.to_owned();
    }
    let separator = if existing.ends_with('\n') { "\n" } else { "\n\n" };
    format!("{existing}{separator}{entry}")
}
