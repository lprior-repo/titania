use std::{
    fmt, fs, io,
    path::{Path, PathBuf},
};

#[derive(Debug)]
pub(crate) struct ReportReadError {
    path: PathBuf,
    source: io::Error,
}

impl fmt::Display for ReportReadError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "InputError: cannot read report {}: {}", self.path.display(), self.source)
    }
}

impl std::error::Error for ReportReadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

pub(crate) fn read_report(path: &Path) -> Result<String, ReportReadError> {
    fs::read_to_string(path).map_err(|source| ReportReadError { path: path.to_path_buf(), source })
}
