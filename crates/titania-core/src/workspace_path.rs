use core::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use unicode_normalization::UnicodeNormalization;

use crate::error::WorkspacePathError;

#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WorkspacePath(String);

impl WorkspacePath {
    pub fn new(s: &str) -> Result<Self, WorkspacePathError> {
        let normalized: String = s.nfc().collect();
        validate_workspace_path(&normalized)?;
        Ok(Self(single_spelling(&normalized)))
    }

    #[must_use]
    pub fn is_deceptive_char(ch: char) -> bool {
        ch.is_control()
            || matches!(
                ch,
                '\u{061C}'
                    | '\u{200B}'
                    | '\u{200E}'..='\u{200F}'
                    | '\u{2028}'..='\u{202E}'
                    | '\u{2060}'..='\u{2069}'
                    | '\u{FEFF}'
            )
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    #[must_use]
    pub fn segment_count(&self) -> usize {
        self.0.split('/').filter(|s| !s.is_empty()).count()
    }

    #[must_use]
    pub fn starts_with_segment(&self, segment: &str) -> bool {
        self.0.split('/').next().is_some_and(|first| first == segment)
    }
}

fn single_spelling(path: &str) -> String {
    let segments: Vec<&str> = path.split('/').filter(|part| !matches!(*part, "" | ".")).collect();
    if segments.is_empty() { String::from(".") } else { segments.join("/") }
}

fn validate_workspace_path(s: &str) -> Result<(), WorkspacePathError> {
    check_non_empty(s)?;
    check_no_drive_absolute(s)?;
    check_no_backslash(s)?;
    check_no_unc(s)?;
    check_relative(s)?;
    check_no_null(s)?;
    check_no_deceptive_chars(s)?;
    check_no_dotdot(s)?;
    Ok(())
}

const fn check_non_empty(s: &str) -> Result<(), WorkspacePathError> {
    if s.is_empty() {
        return Err(WorkspacePathError::Empty);
    }
    Ok(())
}

fn check_no_drive_absolute(s: &str) -> Result<(), WorkspacePathError> {
    let bytes = s.as_bytes();
    let Some((first, rest)) = bytes.split_first() else {
        return Ok(());
    };
    if !first.is_ascii_alphabetic() || rest.first() != Some(&b':') {
        return Ok(());
    }
    let prefix = s.get(..2).map_or_else(|| format!("{first}:"), ToOwned::to_owned);
    Err(WorkspacePathError::DriveAbsolute(prefix))
}

fn check_relative(s: &str) -> Result<(), WorkspacePathError> {
    if s.starts_with('/') {
        return Err(WorkspacePathError::LeadingSlash);
    }
    Ok(())
}

fn check_no_backslash(s: &str) -> Result<(), WorkspacePathError> {
    if s.as_bytes().contains(&b'\\') {
        return Err(WorkspacePathError::ContainsBackslash);
    }
    Ok(())
}

fn check_no_unc(s: &str) -> Result<(), WorkspacePathError> {
    if s.starts_with("//") {
        return Err(WorkspacePathError::UncForm);
    }
    Ok(())
}

fn check_no_null(s: &str) -> Result<(), WorkspacePathError> {
    if s.as_bytes().contains(&0) {
        return Err(WorkspacePathError::ContainsNull);
    }
    Ok(())
}

fn check_no_deceptive_chars(s: &str) -> Result<(), WorkspacePathError> {
    let Some(found) = s.chars().find(|ch| WorkspacePath::is_deceptive_char(*ch)) else {
        return Ok(());
    };
    Err(u8::try_from(found)
        .map_or(WorkspacePathError::DeceptiveChar(found), WorkspacePathError::ControlByte))
}

fn check_no_dotdot(s: &str) -> Result<(), WorkspacePathError> {
    if s.split('/').any(|seg| seg == "..") {
        return Err(WorkspacePathError::ContainsDotDot);
    }
    Ok(())
}

impl fmt::Display for WorkspacePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for WorkspacePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "WorkspacePath({})", self.0)
    }
}

impl AsRef<str> for WorkspacePath {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Serialize for WorkspacePath {
    fn serialize<S: Serializer>(&self, ser: S) -> Result<S::Ok, S::Error> {
        ser.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for WorkspacePath {
    fn deserialize<D: Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        let s = <std::borrow::Cow<'_, str> as Deserialize>::deserialize(de)?;
        Self::new(&s).map_err(serde::de::Error::custom)
    }
}

impl TryFrom<&str> for WorkspacePath {
    type Error = WorkspacePathError;

    fn try_from(s: &str) -> Result<Self, Self::Error> {
        Self::new(s)
    }
}
