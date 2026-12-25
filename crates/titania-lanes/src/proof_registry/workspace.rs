use std::path::Path;

use super::{
    audit::audit,
    classify::DiscoveredSource,
    registry::{PROOF_OBLIGATIONS_PATH, parse_registry},
};
use thiserror::Error;

pub const PROOF_SOURCE_ROOT: &str = "verification/verus";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadError {
    pub path: String,
    pub kind: ReadErrorKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadErrorKind {
    NotFound,
    Io,
}

#[derive(Debug, Error)]
pub enum WorkspaceAuditError {
    #[error("cannot read proof-obligation registry: {0}")]
    RegistryUnreadable(String),
    #[error(transparent)]
    RegistryInvalid(#[from] super::registry::RegistryError),
    #[error("cannot open proof source root: {0}")]
    SourceRootUnreadable(String),
    #[error("cannot list proof source root: {0}")]
    SourceListingFailed(String),
}

pub fn audit_workspace(root: &Path) -> Result<super::audit::AuditReport, WorkspaceAuditError> {
    let text = std::fs::read_to_string(root.join(PROOF_OBLIGATIONS_PATH))
        .map_err(|error| WorkspaceAuditError::RegistryUnreadable(error.to_string()))?;
    let registry = parse_registry(&text)?;
    let discovered = discover_sources(root)?;
    Ok(audit(|path| read_workspace_file(root, path), &registry, &discovered))
}

fn read_workspace_file(root: &Path, path: &str) -> Result<String, ReadError> {
    read_plain_file(root, path)
        .map_err(|error| ReadError { path: path.to_owned(), kind: read_error_kind(&error) })
}

fn read_plain_file(root: &Path, path: &str) -> std::io::Result<String> {
    let real = root.join(path).canonicalize()?;
    if real != root.canonicalize()?.join(path) || !real.is_file() {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    std::fs::read_to_string(real)
}

fn read_error_kind(error: &std::io::Error) -> ReadErrorKind {
    match error.kind() {
        std::io::ErrorKind::NotFound => ReadErrorKind::NotFound,
        _ => ReadErrorKind::Io,
    }
}

fn discover_sources(root: &Path) -> Result<Vec<DiscoveredSource>, WorkspaceAuditError> {
    let entries = std::fs::read_dir(root.join(PROOF_SOURCE_ROOT))
        .map_err(|error| WorkspaceAuditError::SourceRootUnreadable(error.to_string()))?
        .collect::<Result<Vec<std::fs::DirEntry>, std::io::Error>>()
        .map_err(|error| WorkspaceAuditError::SourceListingFailed(error.to_string()))?;
    Ok(entries.iter().filter_map(entry_source).collect())
}

fn entry_source(entry: &std::fs::DirEntry) -> Option<DiscoveredSource> {
    let candidate = match entry.file_type() {
        Ok(kind) if kind.is_dir() => !is_empty_folder(&entry.path()),
        Ok(kind) if kind.is_symlink() => is_proof_candidate(entry) || entry.path().is_dir(),
        Ok(kind) => kind.is_file() && is_proof_candidate(entry),
        Err(_) => true,
    };
    if !candidate {
        return None;
    }
    let name = entry.file_name().to_string_lossy().into_owned();
    Some(DiscoveredSource { path: format!("{PROOF_SOURCE_ROOT}/{name}"), production: true })
}

fn is_empty_folder(path: &Path) -> bool {
    std::fs::read_dir(path).is_ok_and(|mut entries| entries.next().is_none())
}

fn is_proof_candidate(entry: &std::fs::DirEntry) -> bool {
    entry.path().extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("rs") || extension.eq_ignore_ascii_case("vr")
    })
}

#[cfg(test)]
mod tests {
    use super::{PROOF_SOURCE_ROOT, ReadErrorKind, discover_sources, read_error_kind};

    #[test]
    fn missing_files_read_as_not_found_and_others_as_io() {
        let missing = std::io::Error::from(std::io::ErrorKind::NotFound);
        assert_eq!(read_error_kind(&missing), ReadErrorKind::NotFound);
        let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert_eq!(read_error_kind(&denied), ReadErrorKind::Io);
    }

    #[test]
    fn discovery_lists_only_rust_and_verus_files() {
        let root =
            std::env::temp_dir().join(format!("titania-proof-discovery-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&root));
        let dir = root.join(PROOF_SOURCE_ROOT);
        std::fs::create_dir_all(dir.join("nested.rs")).expect("create proof dir");
        std::fs::write(dir.join("a.rs"), "").expect("write rs");
        std::fs::write(dir.join("b.vr"), "").expect("write vr");
        std::fs::write(dir.join("notes.txt"), "").expect("write txt");
        let mut found: Vec<String> = discover_sources(&root)
            .expect("discovery succeeds")
            .into_iter()
            .map(|source| source.path)
            .collect();
        found.sort();
        assert_eq!(found, vec!["verification/verus/a.rs", "verification/verus/b.vr"]);
        drop(std::fs::remove_dir_all(&root));
    }
}
