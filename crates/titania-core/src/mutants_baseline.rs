use serde::{Deserialize, Serialize};

use crate::{error::MutantsBaselineError, proof_id::MutantId};

pub const MUTANTS_BASELINE_SCHEMA_VERSION: u32 = 1;

pub const ACCEPTED_BY_RULE_FAMILY: &str = "mutant-accept";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MutantBaselineEntry {
    pub mutation_id: MutantId,
    pub accepted_by_rule: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_on_unix: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MutantsBaseline {
    pub schema_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub computed_at: Option<String>,
    pub entries: Vec<MutantBaselineEntry>,
}

impl Default for MutantsBaseline {
    fn default() -> Self {
        Self::empty()
    }
}

impl MutantsBaseline {
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            schema_version: MUTANTS_BASELINE_SCHEMA_VERSION,
            computed_at: None,
            entries: Vec::new(),
        }
    }

    #[must_use]
    pub const fn from_bypasses(entries: Vec<MutantBaselineEntry>) -> Self {
        Self { schema_version: MUTANTS_BASELINE_SCHEMA_VERSION, computed_at: None, entries }
    }

    pub fn parse_str(contents: &str, path: &str) -> Result<Self, MutantsBaselineError> {
        let path_label: Box<str> = Box::from(path);
        let baseline: Self =
            serde_json::from_str(contents).map_err(|error| MutantsBaselineError::JsonParse {
                path: path_label.clone(),
                reason: error.to_string().into_boxed_str(),
            })?;
        baseline.validate(path)?;
        Ok(baseline)
    }

    #[must_use]
    pub fn contains(&self, mutation_id: &MutantId, now_unix: u64) -> bool {
        self.entries.iter().any(|entry| entry_covers(entry, mutation_id, now_unix))
    }

    #[must_use]
    pub fn diff<'a>(&self, survivors: &'a [MutantId], now_unix: u64) -> Vec<&'a MutantId> {
        survivors.iter().filter(|id| !self.contains(id, now_unix)).collect()
    }

    #[must_use]
    pub fn entries(&self) -> &[MutantBaselineEntry] {
        &self.entries
    }

    #[must_use]
    pub const fn schema_version(&self) -> u32 {
        self.schema_version
    }

    fn validate(&self, path: &str) -> Result<(), MutantsBaselineError> {
        check_schema_version(self.schema_version, path)?;
        validate_entries(&self.entries, path)
    }
}

fn check_schema_version(found: u32, path: &str) -> Result<(), MutantsBaselineError> {
    let expected = MUTANTS_BASELINE_SCHEMA_VERSION;
    if found != expected {
        return Err(MutantsBaselineError::UnsupportedSchemaVersion {
            path: Box::from(path),
            found,
            expected,
        });
    }
    Ok(())
}

fn validate_entries(
    entries: &[MutantBaselineEntry],
    path: &str,
) -> Result<(), MutantsBaselineError> {
    entries.iter().try_for_each(|entry| {
        let rule_expiry = validate_accepted_by_rule(&entry.accepted_by_rule, path)?;
        validate_expiry_consistency(entry, rule_expiry, path)?;
        validate_reason(&entry.reason, path)
    })
}

fn validate_expiry_consistency(
    entry: &MutantBaselineEntry,
    rule_expiry: Option<u64>,
    path: &str,
) -> Result<(), MutantsBaselineError> {
    if rule_expiry == entry.expires_on_unix {
        return Ok(());
    }
    Err(MutantsBaselineError::InvalidAcceptedByRule {
        path: Box::from(path),
        accepted_by_rule: Box::from(entry.accepted_by_rule.as_str()),
        reason: Box::from("expiry segment in accepted_by_rule does not match expires_on_unix"),
    })
}

fn validate_reason(reason: &str, path: &str) -> Result<(), MutantsBaselineError> {
    let has_content = reason.chars().any(|ch| !ch.is_whitespace() && !ch.is_control());
    let has_control = reason.chars().any(char::is_control);
    if has_content && !has_control {
        Ok(())
    } else {
        Err(MutantsBaselineError::InvalidReason {
            path: Box::from(path),
            reason: Box::from(reason),
        })
    }
}

fn validate_accepted_by_rule(
    accepted_by_rule: &str,
    path: &str,
) -> Result<Option<u64>, MutantsBaselineError> {
    match parse_accepted_rule_expiry(accepted_by_rule) {
        Ok(expiry) => Ok(expiry),
        Err(reason) => Err(MutantsBaselineError::InvalidAcceptedByRule {
            path: Box::from(path),
            accepted_by_rule: Box::from(accepted_by_rule),
            reason: Box::from(reason),
        }),
    }
}

fn parse_accepted_rule_expiry(accepted_by_rule: &str) -> Result<Option<u64>, &'static str> {
    let Some(rest) = accepted_by_rule.strip_prefix(ACCEPTED_BY_RULE_FAMILY) else {
        return Err("must start with `mutant-accept`");
    };
    let Some(rest) = rest.strip_prefix('/') else {
        return Err("missing `/` after `mutant-accept`");
    };
    let mut iter = rest.split('/');
    let owner: &str = iter.next().map_or("", |value| value);
    let reason_segment: &str = iter.next().map_or("", |value| value);
    let expiry: &str = iter.next().map_or("", |value| value);
    let overflow: bool = iter.next().is_some();
    if overflow || !has_visible_content(owner) || !has_visible_content(reason_segment) {
        return Err("must have exactly three non-empty `/`-separated segments");
    }
    if expiry.is_empty() {
        return Err("must have exactly three non-empty `/`-separated segments");
    }
    parse_expiry_segment(expiry)
}

fn has_visible_content(segment: &str) -> bool {
    !segment.trim().is_empty() && !segment.chars().any(char::is_control)
}

fn parse_expiry_segment(expiry: &str) -> Result<Option<u64>, &'static str> {
    if expiry == "never" {
        return Ok(None);
    }
    parse_positive_u64_strict(expiry)
        .map(Some)
        .ok_or("expiry must be `never` or a positive integer")
}

fn parse_positive_u64_strict(s: &str) -> Option<u64> {
    let parsed: Option<u64> = s.bytes().try_fold(0u64, |acc, byte| -> Option<u64> {
        let digit = u64::from(byte.checked_sub(b'0')?);
        let valid = digit <= 9;
        let next = acc.checked_mul(10)?.checked_add(digit)?;
        valid.then_some(next)
    });
    parsed.filter(|&value| value > 0)
}

#[must_use]
fn entry_covers(entry: &MutantBaselineEntry, mutation_id: &MutantId, now_unix: u64) -> bool {
    let id_match = entry.mutation_id == *mutation_id;
    let in_date = entry.expires_on_unix.is_none_or(|exp| now_unix <= exp);
    id_match && in_date
}
