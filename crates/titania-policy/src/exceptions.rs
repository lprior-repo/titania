use serde::Deserialize;
use titania_core::{RuleId, WorkspacePath};

use crate::parse_iso_days;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exception {
    pub rule_id: RuleId,
    pub path: WorkspacePath,
    pub owner: Box<str>,
    pub reason: Box<str>,
    pub expires_on: Box<str>,
    pub review: Box<str>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExceptionsDocument {
    #[serde(default)]
    exceptions: Vec<ExceptionWire>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExceptionWire {
    rule_id: Option<String>,
    path: Option<String>,
    owner: Option<String>,
    reason: Option<String>,
    expires_on: Option<String>,
    review: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExceptionError {
    ParseError { message: Box<str> },
    MissingField { field: &'static str },
    InvalidField { field: &'static str, message: Box<str> },
    ExceptionExpired { rule_id: Box<str>, expires_on: Box<str>, today: Box<str> },
}

impl ExceptionError {
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::ExceptionExpired { .. } => "POLICY_EXCEPTION_EXPIRED",
            Self::InvalidField { .. } => "POLICY_EXCEPTION_INVALID_FIELD",
            Self::ParseError { .. } => "POLICY_EXCEPTION_PARSE_ERROR",
            Self::MissingField { .. } => "POLICY_EXCEPTION_MISSING_FIELD",
        }
    }
}

impl std::fmt::Display for ExceptionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&exception_detail(self))
    }
}

fn exception_detail(error: &ExceptionError) -> String {
    match error {
        ExceptionError::ParseError { message } => message.to_string(),
        ExceptionError::MissingField { field } => format!("missing required field: {field}"),
        ExceptionError::InvalidField { field, message } => format!("{field}: {message}"),
        ExceptionError::ExceptionExpired { rule_id, expires_on, today } => {
            format!("exception for rule {rule_id} expired on {expires_on} (today {today})")
        }
    }
}

impl std::error::Error for ExceptionError {}

pub fn parse_exceptions(content: &str, today: &str) -> Result<Vec<Exception>, ExceptionError> {
    let today_date = parse_date(today, "today")?;
    toml_edit::de::from_str::<ExceptionsDocument>(content)
        .map_err(|error| ExceptionError::ParseError {
            message: error.to_string().into_boxed_str(),
        })?
        .exceptions
        .into_iter()
        .map(|wire| validate_exception(wire, today, today_date))
        .collect()
}

fn validate_exception(
    wire: ExceptionWire,
    today_text: &str,
    today: i64,
) -> Result<Exception, ExceptionError> {
    let rule_id_text = required(wire.rule_id, "rule_id")?;
    let path_text = required(wire.path, "path")?;
    let owner = required_boxed(wire.owner, "owner")?;
    let reason = required_boxed(wire.reason, "reason")?;
    let expires_on = required_boxed(wire.expires_on, "expires_on")?;
    let review = required_boxed(wire.review, "review")?;
    check_text(&owner, "owner", &[])?;
    check_text(&reason, "reason", &['\n', '\r', '\t'])?;
    check_text(&review, "review", &[])?;
    let rule_id = validated_rule_id(&rule_id_text)?;
    let path = validated_path(&path_text)?;
    let expires_on_date = parse_date(&expires_on, "expires_on")?;
    reject_expired(&rule_id, &expires_on, expires_on_date, today_text, today)?;
    Ok(Exception { rule_id, path, owner, reason, expires_on, review })
}

fn check_text(value: &str, field: &'static str, allowed: &[char]) -> Result<(), ExceptionError> {
    let hostile = |ch: &char| WorkspacePath::is_deceptive_char(*ch) && !allowed.contains(ch);
    value.chars().find(hostile).map_or(Ok(()), |found| {
        Err(ExceptionError::InvalidField {
            field,
            message: format!("must not contain the control or invisible character {found:?}")
                .into_boxed_str(),
        })
    })
}

fn validated_rule_id(value: &str) -> Result<RuleId, ExceptionError> {
    RuleId::new(value).map_err(|error| ExceptionError::InvalidField {
        field: "rule_id",
        message: error.to_string().into_boxed_str(),
    })
}

fn validated_path(value: &str) -> Result<WorkspacePath, ExceptionError> {
    WorkspacePath::new(value).map_err(|error| ExceptionError::InvalidField {
        field: "path",
        message: error.to_string().into_boxed_str(),
    })
}

fn reject_expired(
    rule_id: &RuleId,
    expires_on_text: &str,
    expires_on: i64,
    today_text: &str,
    today: i64,
) -> Result<(), ExceptionError> {
    if expires_on >= today {
        return Ok(());
    }
    Err(ExceptionError::ExceptionExpired {
        rule_id: rule_id.as_str().into(),
        expires_on: expires_on_text.into(),
        today: today_text.into(),
    })
}

fn required(value: Option<String>, field: &'static str) -> Result<String, ExceptionError> {
    value
        .filter(|candidate| !candidate.trim().is_empty())
        .ok_or(ExceptionError::MissingField { field })
}

fn required_boxed(value: Option<String>, field: &'static str) -> Result<Box<str>, ExceptionError> {
    required(value, field).map(String::into_boxed_str)
}

fn parse_date(value: &str, field: &'static str) -> Result<i64, ExceptionError> {
    parse_iso_days(value).ok_or_else(|| invalid_date(field))
}

#[must_use]
fn invalid_date(field: &'static str) -> ExceptionError {
    ExceptionError::InvalidField {
        field,
        message: "date must be a canonical zero-padded YYYY-MM-DD calendar date".into(),
    }
}
