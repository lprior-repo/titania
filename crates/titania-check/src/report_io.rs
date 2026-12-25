use std::{
    fmt, fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

use serde_json::Value;
use titania_output::report_shape::{ReportInputError, parse_json_input, parse_report_json};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InputRole {
    Report,
    BaselineReport,
    CurrentReport,
    Baseline,
}

impl InputRole {
    const fn label(self) -> &'static str {
        match self {
            Self::Report => "report",
            Self::BaselineReport => "baseline report",
            Self::CurrentReport => "current report",
            Self::Baseline => "baseline",
        }
    }
}

#[derive(Debug)]
pub(crate) enum ReportReadError {
    Unreadable { role: InputRole, path: PathBuf, source: io::Error },
    NotAReport { role: InputRole, path: PathBuf, source: ReportInputError },
}

impl ReportReadError {
    fn parts(&self) -> (&'static str, InputRole, &Path, &dyn fmt::Display) {
        match self {
            Self::Unreadable { role, path, source } => ("cannot read ", *role, path, source),
            Self::NotAReport { role, path, source } => ("", *role, path, source),
        }
    }
}

impl fmt::Display for ReportReadError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (lead, role, path, cause) = self.parts();
        write!(formatter, "InputError: {lead}{} {}: {cause}", role.label(), path.display())
    }
}

impl std::error::Error for ReportReadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Unreadable { source, .. } => Some(source),
            Self::NotAReport { source, .. } => Some(source),
        }
    }
}

pub(crate) const MAX_INPUT_BYTES: u64 = 64 * 1024 * 1024;

pub(crate) fn read_capped(path: &Path, limit: u64) -> io::Result<String> {
    let mut bytes = Vec::new();
    let read = fs::File::open(path)?.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
    if u64::try_from(read).is_ok_and(|read| read <= limit) {
        return String::from_utf8(bytes)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error));
    }
    Err(io::Error::other(format!("larger than the {limit}-byte input limit")))
}

pub(crate) fn read_text(role: InputRole, path: &Path) -> Result<String, ReportReadError> {
    read_capped(path, MAX_INPUT_BYTES).map_err(|source| ReportReadError::Unreadable {
        role,
        path: path.to_path_buf(),
        source,
    })
}

pub(crate) fn read_json(role: InputRole, path: &Path) -> Result<Value, ReportReadError> {
    let raw = read_text(role, path)?;
    parse_json_input(&raw).map_err(|source| not_a_report(role, path, source))
}

pub(crate) fn read_report(role: InputRole, path: &Path) -> Result<Value, ReportReadError> {
    let raw = read_text(role, path)?;
    parse_report_json(&raw).map_err(|source| not_a_report(role, path, source))
}

fn not_a_report(role: InputRole, path: &Path, source: ReportInputError) -> ReportReadError {
    ReportReadError::NotAReport { role, path: path.to_path_buf(), source }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use std::error::Error as _;

    use super::{InputRole, ReportReadError, read_capped, read_json, read_report, read_text};

    #[test]
    fn unreadable_input_names_its_role_and_path() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing = dir.path().join("absent.json");
        let error = read_text(InputRole::Baseline, &missing).expect_err("missing file");
        assert!(matches!(error, ReportReadError::Unreadable { role: InputRole::Baseline, .. }));
        assert!(
            error
                .to_string()
                .starts_with(&format!("InputError: cannot read baseline {}: ", missing.display())),
            "{error}"
        );
    }

    #[test]
    fn input_is_read_up_to_its_limit_and_no_further() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("input");
        fs::write(&path, "12345").expect("write");
        assert_eq!(read_capped(&path, 5).expect("at the limit"), "12345");
        let error = read_capped(&path, 4).expect_err("over the limit");
        assert_eq!(error.to_string(), "larger than the 4-byte input limit");
    }

    #[cfg(unix)]
    #[test]
    fn an_endless_input_is_refused() {
        let error = read_capped(std::path::Path::new("/dev/zero"), 4096).expect_err("endless");
        assert_eq!(error.to_string(), "larger than the 4096-byte input limit");
    }

    #[test]
    fn malformed_report_is_refused_but_still_reads_as_json() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("bare.json");
        fs::write(&path, "{\"variant\":\"Reject\"}").expect("write");
        let error = read_report(InputRole::CurrentReport, &path).expect_err("bare Reject");
        assert_eq!(
            error.to_string(),
            format!(
                "InputError: current report {}: input is not a Titania report: Reject report is missing required field `code_findings`",
                path.display()
            )
        );
        assert!(read_json(InputRole::Report, &path).is_ok_and(|value| value.is_object()));
    }

    #[test]
    fn invalid_json_is_not_a_report_for_both_readers() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("junk.json");
        fs::write(&path, "not json").expect("write");
        let messages: Vec<String> = [
            read_json(InputRole::Report, &path).map(|_| ()),
            read_report(InputRole::Report, &path).map(|_| ()),
        ]
        .into_iter()
        .map(|result| result.map_or_else(|error| error.to_string(), |()| String::new()))
        .collect();
        messages.iter().for_each(|message| {
            assert!(message.contains("not a Titania report"), "{message}");
            assert!(message.contains("failed to parse report JSON"), "{message}");
        });
    }

    #[test]
    fn read_errors_expose_their_cause() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing = dir.path().join("absent.json");
        let unreadable = read_text(InputRole::Baseline, &missing).expect_err("missing file");
        assert!(unreadable.source().is_some());

        let junk = dir.path().join("junk.json");
        fs::write(&junk, "not json").expect("write");
        let not_a_report = read_report(InputRole::Report, &junk).expect_err("junk input");
        assert!(not_a_report.source().is_some());
    }
}
