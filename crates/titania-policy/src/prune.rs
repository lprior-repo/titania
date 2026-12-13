use serde::Serialize;
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table};

use crate::{days_between_iso_dates, parse_iso_days};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PrunedExceptionEntry {
    pub rule_id: String,
    pub path: String,
    pub owner: String,
    pub expires_on: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PruneReport {
    pub today: String,
    pub kept_count: usize,
    pub removed_count: usize,
    pub removed: Vec<PrunedExceptionEntry>,
    pub rendered_toml: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PruneError {
    InvalidDate(String),
    ParseToml(String),
    InvalidSchema(String),
}

impl std::fmt::Display for PruneError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidDate(date) => write!(f, "invalid ISO date: {date}"),
            Self::ParseToml(msg) => write!(f, "failed to parse exceptions TOML: {msg}"),
            Self::InvalidSchema(msg) => write!(f, "invalid exceptions TOML schema: {msg}"),
        }
    }
}

impl std::error::Error for PruneError {}

pub fn prune_expired_exceptions(
    toml_content: &str,
    today: &str,
) -> Result<PruneReport, PruneError> {
    if parse_iso_days(today).is_none() {
        return Err(PruneError::InvalidDate(today.to_owned()));
    }
    let doc: DocumentMut =
        toml_content.parse().map_err(|err| PruneError::ParseToml(format!("{err}")))?;
    let Some(item) = doc.get("exceptions") else {
        return Ok(PruneReport {
            today: today.to_owned(),
            kept_count: 0,
            removed_count: 0,
            removed: Vec::new(),
            rendered_toml: String::new(),
        });
    };
    let Some(array) = item.as_array_of_tables() else {
        return Err(PruneError::InvalidSchema(String::from(
            "'exceptions' must be an array of tables ([[exceptions]])",
        )));
    };
    partition_exceptions(array, today)
}

fn partition_exceptions(array: &ArrayOfTables, today: &str) -> Result<PruneReport, PruneError> {
    let mut kept = ArrayOfTables::new();
    let mut removed = Vec::new();
    for table in array {
        classify_table(table, today, &mut kept, &mut removed)?;
    }
    let kept_count = kept.len();
    let rendered_toml = render_kept_tables(kept);
    Ok(PruneReport {
        today: today.to_owned(),
        kept_count,
        removed_count: removed.len(),
        removed,
        rendered_toml,
    })
}

fn classify_table(
    table: &Table,
    today: &str,
    kept: &mut ArrayOfTables,
    removed: &mut Vec<PrunedExceptionEntry>,
) -> Result<(), PruneError> {
    let expires_on = table
        .get("expires_on")
        .and_then(Item::as_str)
        .ok_or_else(|| PruneError::InvalidSchema(String::from("exception missing expires_on")))?;
    let delta = days_between_iso_dates(today, expires_on).ok_or_else(|| {
        PruneError::InvalidSchema(format!("invalid expires_on date '{expires_on}'"))
    })?;
    if delta < 0 {
        removed.push(build_pruned_entry(table, expires_on));
    } else {
        kept.push(table.clone());
    }
    Ok(())
}

fn build_pruned_entry(table: &Table, expires_on: &str) -> PrunedExceptionEntry {
    let rule_id = table.get("rule_id").and_then(Item::as_str).map_or("UNKNOWN", |v| v).to_owned();
    let path = table.get("path").and_then(Item::as_str).map_or("", |v| v).to_owned();
    let owner = table.get("owner").and_then(Item::as_str).map_or("", |v| v).to_owned();
    PrunedExceptionEntry { rule_id, path, owner, expires_on: expires_on.to_owned() }
}

fn render_kept_tables(kept: ArrayOfTables) -> String {
    if kept.is_empty() {
        return String::new();
    }
    let mut out = DocumentMut::new();
    drop(out.insert("exceptions", Item::ArrayOfTables(kept)));
    out.to_string()
}
