use serde::Serialize;
use toml_edit::{ArrayOfTables, DocumentMut, Item, RawString, Table};

use crate::{days_between_iso_dates, parse_exceptions, parse_iso_days};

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
    let mut doc: DocumentMut =
        toml_content.parse().map_err(|err| PruneError::ParseToml(format!("{err}")))?;
    let partition = doc
        .get("exceptions")
        .map_or_else(|| Ok(Partition::default()), |item| partition(item, today))?;
    let kept_count = partition.kept.len();
    let removed = partition.removed;
    if !removed.is_empty() {
        drop(doc.insert("exceptions", Item::ArrayOfTables(partition.kept)));
        let trailing = partition.orphaned + doc.trailing().as_str().map_or("", |text| text);
        doc.set_trailing(trailing);
    }
    let rendered_toml = doc.to_string();
    let _valid = parse_exceptions(&rendered_toml, today)
        .map_err(|error| PruneError::InvalidSchema(error.to_string()))?;
    Ok(PruneReport {
        today: today.to_owned(),
        kept_count,
        removed_count: removed.len(),
        removed,
        rendered_toml,
    })
}

#[derive(Default)]
struct Partition {
    kept: ArrayOfTables,
    removed: Vec<PrunedExceptionEntry>,
    orphaned: String,
}

fn partition(item: &Item, today: &str) -> Result<Partition, PruneError> {
    item.as_array_of_tables()
        .ok_or_else(|| {
            PruneError::InvalidSchema(String::from(
                "'exceptions' must be an array of tables ([[exceptions]])",
            ))
        })?
        .iter()
        .try_fold(Partition::default(), |partition, table| place(partition, table, today))
}

fn place(mut partition: Partition, table: &Table, today: &str) -> Result<Partition, PruneError> {
    let lead = table.decor().prefix().and_then(RawString::as_str).map_or("", |text| text);
    if let Some(entry) = expired_entry(table, today)? {
        partition.orphaned.push_str(&detached_comments(lead));
        partition.removed.push(entry);
        return Ok(partition);
    }
    let mut live = table.clone();
    live.decor_mut().set_prefix(std::mem::take(&mut partition.orphaned) + lead);
    partition.kept.push(live);
    Ok(partition)
}

fn detached_comments(lead: &str) -> String {
    lead.rsplit_once("\n\n")
        .filter(|(detached, _)| detached.contains('#'))
        .map_or_else(String::new, |(detached, _)| format!("{detached}\n\n"))
}

fn expired_entry(table: &Table, today: &str) -> Result<Option<PrunedExceptionEntry>, PruneError> {
    let expires_on = table
        .get("expires_on")
        .and_then(Item::as_str)
        .ok_or_else(|| PruneError::InvalidSchema(String::from("exception missing expires_on")))?;
    let delta = days_between_iso_dates(today, expires_on).ok_or_else(|| {
        PruneError::InvalidSchema(format!("invalid expires_on date '{expires_on}'"))
    })?;
    Ok((delta < 0).then(|| build_pruned_entry(table, expires_on)))
}

fn build_pruned_entry(table: &Table, expires_on: &str) -> PrunedExceptionEntry {
    let rule_id = table.get("rule_id").and_then(Item::as_str).map_or("UNKNOWN", |v| v).to_owned();
    let path = table.get("path").and_then(Item::as_str).map_or("", |v| v).to_owned();
    let owner = table.get("owner").and_then(Item::as_str).map_or("", |v| v).to_owned();
    PrunedExceptionEntry { rule_id, path, owner, expires_on: expires_on.to_owned() }
}
