use std::{
    collections::TryReserveError,
    fs::{DirEntry, ReadDir},
    path::{Path, PathBuf},
};

use thiserror::Error;

const SKIP_DIRS: &[&str] = &["target"];
const MANIFEST: &str = "Cargo.toml";

const SOURCE_WALK_LIMITS: WalkLimits = WalkLimits {
    steps: 250_000,
    depth: 64,
    files: 50_000,
    path_bytes: 4_096,
    admitted_path_bytes: 67_108_864,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceWalkResource {
    Steps,
    DirectoryDepth,
    SourceFiles,
    PathBytes,
    AdmittedPathBytes,
}

#[derive(Debug, Error)]
pub enum SourceWalkError {
    #[error("source walk failed at {path}: {source}")]
    ReadDir { path: PathBuf, source: std::io::Error },
    #[error("source entry read failed at {path}: {source}")]
    Entry { path: PathBuf, source: std::io::Error },
    #[error("source path {path} is outside target root: {source}")]
    OutsideRoot { path: PathBuf, source: std::path::StripPrefixError },
    #[error("source walk exhausted {resource:?} limit {limit}; inventory is incomplete")]
    LimitExceeded { resource: SourceWalkResource, limit: usize },
    #[error("source walk could not reserve collection storage: {source}")]
    Allocation { source: TryReserveError },
    #[error("source walk stack invariant violated")]
    InvalidTraversalStack,
    #[error("workspace manifest {path} is unreadable: {message}")]
    Manifest { path: PathBuf, message: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceInventory {
    pub files: Vec<PathBuf>,
    pub crate_roots: Vec<PathBuf>,
}

#[derive(Debug, Default)]
struct WorkspaceMembers {
    declared: bool,
    members: Vec<String>,
    excluded: Vec<String>,
}

fn manifest_error(path: &Path, source: &dyn std::fmt::Display) -> SourceWalkError {
    SourceWalkError::Manifest { path: path.to_path_buf(), message: source.to_string() }
}

fn load_workspace_members(root: &Path) -> Result<WorkspaceMembers, SourceWalkError> {
    let manifest = root.join(MANIFEST);
    if !manifest.is_file() {
        return Ok(WorkspaceMembers::default());
    }
    let text =
        std::fs::read_to_string(&manifest).map_err(|source| manifest_error(&manifest, &source))?;
    let document = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|source| manifest_error(&manifest, &source))?;
    let workspace = document.get("workspace").and_then(toml_edit::Item::as_table_like);
    Ok(workspace.map_or_else(WorkspaceMembers::default, |table| WorkspaceMembers {
        declared: true,
        members: string_array(table, "members"),
        excluded: string_array(table, "exclude"),
    }))
}

impl WorkspaceMembers {
    fn admits(&self, relative: &str) -> bool {
        self.declared
            && self.members.iter().any(|pattern| pattern_matches(pattern, relative))
            && !self.excluded.iter().any(|pattern| pattern_matches(pattern, relative))
    }
}

fn string_array(table: &dyn toml_edit::TableLike, key: &str) -> Vec<String> {
    table.get(key).and_then(toml_edit::Item::as_array).map_or_else(Vec::new, |array| {
        array.iter().filter_map(|value| value.as_str().map(str::to_owned)).collect()
    })
}

fn pattern_matches(pattern: &str, relative: &str) -> bool {
    let pattern = pattern.trim_start_matches("./").trim_end_matches('/');
    let pattern_parts = pattern.split('/').collect::<Vec<_>>();
    let path_parts = relative.split('/').collect::<Vec<_>>();
    pattern_parts.len() == path_parts.len()
        && pattern_parts.iter().zip(&path_parts).all(|(p, s)| segment_matches(p, s))
}

fn segment_matches(pattern: &str, segment: &str) -> bool {
    let pieces = pattern.split('*').collect::<Vec<_>>();
    match pieces.as_slice() {
        [] => segment.is_empty(),
        [only] => *only == segment,
        [first, middle @ .., last] => segment
            .strip_prefix(first)
            .and_then(|tail| {
                middle
                    .iter()
                    .try_fold(tail, |rest, piece| rest.split_once(piece).map(|(_, after)| after))
            })
            .is_some_and(|rest| rest.ends_with(last)),
    }
}

#[derive(Debug, Clone, Copy)]
struct WalkLimits {
    steps: usize,
    depth: usize,
    files: usize,
    path_bytes: usize,
    admitted_path_bytes: usize,
}

#[derive(Debug)]
struct DirectoryFrame {
    path: PathBuf,
    entries: ReadDir,
}

#[derive(Debug)]
struct SourceWalk {
    frames: Vec<DirectoryFrame>,
    files: Vec<PathBuf>,
    crate_roots: Vec<PathBuf>,
    members: WorkspaceMembers,
    remaining_path_bytes: usize,
}

#[derive(Debug)]
enum WalkProgress {
    Continue,
    Complete,
}

pub fn collect_rust_sources(root: &Path) -> Result<Vec<PathBuf>, SourceWalkError> {
    collect_rust_inventory(root).map(|inventory| inventory.files)
}

pub fn collect_rust_inventory(root: &Path) -> Result<SourceInventory, SourceWalkError> {
    inventory_with_limits(root, SOURCE_WALK_LIMITS)
}

fn inventory_with_limits(
    root: &Path,
    limits: WalkLimits,
) -> Result<SourceInventory, SourceWalkError> {
    require_room(0, limits.steps, SourceWalkResource::Steps)?;
    let mut walk = SourceWalk {
        frames: Vec::new(),
        files: Vec::new(),
        crate_roots: Vec::new(),
        members: load_workspace_members(root)?,
        remaining_path_bytes: limits.admitted_path_bytes,
    };
    walk.enter_directory(root, limits)?;
    walk.record_crate_root(root, root);
    let completion = (0..limits.steps).find_map(|_| match advance_walk(&mut walk, root, limits) {
        Ok(WalkProgress::Continue) => None,
        Ok(WalkProgress::Complete) => Some(Ok(())),
        Err(error) => Some(Err(error)),
    });
    match completion {
        Some(result) => result?,
        None => return Err(limit_error(SourceWalkResource::Steps, limits.steps)),
    }
    walk.files.sort();
    walk.crate_roots.sort();
    Ok(SourceInventory { files: walk.files, crate_roots: walk.crate_roots })
}

fn advance_walk(
    walk: &mut SourceWalk,
    root: &Path,
    limits: WalkLimits,
) -> Result<WalkProgress, SourceWalkError> {
    if walk.frames.is_empty() {
        return Ok(WalkProgress::Complete);
    }
    match poll_top(walk)? {
        Some(entry) => walk.visit_entry(root, &entry, limits),
        None => walk.finish_directory(),
    }
}

fn enter_if_wanted(
    walk: &mut SourceWalk,
    root: &Path,
    path: &Path,
    kind: std::fs::FileType,
    limits: WalkLimits,
) -> Result<(), SourceWalkError> {
    if !kind.is_dir() || skip_dir(root, path) || walk.is_foreign_project(root, path) {
        return Ok(());
    }
    walk.enter_directory(path, limits)?;
    walk.record_crate_root(root, path);
    Ok(())
}

fn push_if_wanted(
    walk: &mut SourceWalk,
    root: &Path,
    path: &Path,
    kind: std::fs::FileType,
    limits: WalkLimits,
) -> Result<(), SourceWalkError> {
    let wanted = kind.is_file() && path.extension().is_some_and(|ext| ext == "rs");
    if !wanted {
        return Ok(());
    }
    walk.push_source(root, path, limits)
}

fn poll_top(walk: &mut SourceWalk) -> Result<Option<DirEntry>, SourceWalkError> {
    let Some(frame) = walk.frames.last_mut() else {
        return Ok(None);
    };
    frame.entries.next().map_or(Ok(None), |entry| {
        entry
            .map(Some)
            .map_err(|source| SourceWalkError::Entry { path: frame.path.clone(), source })
    })
}

impl SourceWalk {
    fn visit_entry(
        &mut self,
        root: &Path,
        entry: &DirEntry,
        limits: WalkLimits,
    ) -> Result<WalkProgress, SourceWalkError> {
        self.visit(root, entry, limits)?;
        Ok(WalkProgress::Continue)
    }

    fn is_foreign_project(&self, root: &Path, path: &Path) -> bool {
        path.join(MANIFEST).is_file()
            && !path
                .strip_prefix(root)
                .map_or(None, slash_joined)
                .is_some_and(|relative| self.members.admits(&relative))
    }

    fn record_crate_root(&mut self, root: &Path, path: &Path) {
        self.crate_roots.extend(crate_root_of(root, path));
    }

    fn finish_directory(&mut self) -> Result<WalkProgress, SourceWalkError> {
        match self.frames.pop() {
            Some(_completed) if self.frames.is_empty() => Ok(WalkProgress::Complete),
            Some(_completed) => Ok(WalkProgress::Continue),
            None => Err(SourceWalkError::InvalidTraversalStack),
        }
    }

    fn visit(
        &mut self,
        root: &Path,
        entry: &DirEntry,
        limits: WalkLimits,
    ) -> Result<(), SourceWalkError> {
        let path = entry.path();
        let _within_budget = check_path_length(&path, limits)?;
        let kind = entry
            .file_type()
            .map_err(|source| SourceWalkError::Entry { path: path.clone(), source })?;
        enter_if_wanted(self, root, &path, kind, limits)?;
        push_if_wanted(self, root, &path, kind, limits)
    }

    fn enter_directory(&mut self, path: &Path, limits: WalkLimits) -> Result<(), SourceWalkError> {
        require_room(self.frames.len(), limits.depth, SourceWalkResource::DirectoryDepth)?;
        self.admit_path(path, limits)?;
        self.frames.try_reserve(1).map_err(|source| SourceWalkError::Allocation { source })?;
        let entries = std::fs::read_dir(path)
            .map_err(|source| SourceWalkError::ReadDir { path: path.to_path_buf(), source })?;
        self.frames.push(DirectoryFrame { path: path.to_path_buf(), entries });
        Ok(())
    }

    fn push_source(
        &mut self,
        root: &Path,
        path: &Path,
        limits: WalkLimits,
    ) -> Result<(), SourceWalkError> {
        require_room(self.files.len(), limits.files, SourceWalkResource::SourceFiles)?;
        let relative = path
            .strip_prefix(root)
            .map_err(|source| SourceWalkError::OutsideRoot { path: path.to_path_buf(), source })?;
        self.admit_path(relative, limits)?;
        self.files.try_reserve(1).map_err(|source| SourceWalkError::Allocation { source })?;
        self.files.push(relative.to_path_buf());
        Ok(())
    }

    fn admit_path(&mut self, path: &Path, limits: WalkLimits) -> Result<(), SourceWalkError> {
        let bytes = check_path_length(path, limits)?;
        let exhausted =
            limit_error(SourceWalkResource::AdmittedPathBytes, limits.admitted_path_bytes);
        let remaining = self.remaining_path_bytes.checked_sub(bytes).ok_or(exhausted)?;
        self.remaining_path_bytes = remaining;
        Ok(())
    }
}

fn check_path_length(path: &Path, limits: WalkLimits) -> Result<usize, SourceWalkError> {
    let bytes = path.as_os_str().as_encoded_bytes().len();
    if bytes > limits.path_bytes {
        return Err(limit_error(SourceWalkResource::PathBytes, limits.path_bytes));
    }
    Ok(bytes)
}

const fn require_room(
    current: usize,
    limit: usize,
    resource: SourceWalkResource,
) -> Result<(), SourceWalkError> {
    if current >= limit {
        return Err(limit_error(resource, limit));
    }
    Ok(())
}

const fn limit_error(resource: SourceWalkResource, limit: usize) -> SourceWalkError {
    SourceWalkError::LimitExceeded { resource, limit }
}

fn crate_root_of(root: &Path, path: &Path) -> Option<PathBuf> {
    path.join(MANIFEST)
        .is_file()
        .then(|| path.strip_prefix(root).map_or(None, |relative| Some(relative.to_path_buf())))
        .flatten()
}

fn slash_joined(path: &Path) -> Option<String> {
    path.components()
        .map(|component| component.as_os_str().to_str())
        .collect::<Option<Vec<_>>>()
        .map(|parts| parts.join("/"))
}

fn skip_dir(root: &Path, path: &Path) -> bool {
    let name = path.file_name().and_then(|name| name.to_str());
    name.is_some_and(|name| name.starts_with('.'))
        || (name.is_some_and(|name| SKIP_DIRS.contains(&name)) && !is_below_src(root, path))
}

fn is_below_src(root: &Path, path: &Path) -> bool {
    path.strip_prefix(root).is_ok_and(|relative| {
        relative
            .parent()
            .is_some_and(|parent| parent.components().any(|part| part.as_os_str() == "src"))
    })
}

#[cfg(test)]
#[path = "run_lane_sources/tests.rs"]
mod tests;
