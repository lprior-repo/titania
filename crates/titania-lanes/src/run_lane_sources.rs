#[path = "run_lane_sources/members.rs"]
mod members;

use std::{
    collections::{BTreeSet, TryReserveError},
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
    crates: BTreeSet<PathBuf>,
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
        crates: members::workspace_crates(root)?,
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
        None => walk.finish_directory(root, limits),
    }
}

fn enter_if_wanted(
    walk: &mut SourceWalk,
    root: &Path,
    path: &Path,
    kind: std::fs::FileType,
    limits: WalkLimits,
) -> Result<(), SourceWalkError> {
    let unwanted = skip_dir(root, path) || is_foreign_project(root, path);
    if !kind.is_dir() || (unwanted && !walk.is_workspace_crate(root, path)) {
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

    fn is_workspace_crate(&self, root: &Path, path: &Path) -> bool {
        path.strip_prefix(root).is_ok_and(|relative| self.crates.contains(relative))
    }

    fn record_crate_root(&mut self, root: &Path, path: &Path) {
        self.crate_roots.extend(crate_root_of(root, path));
    }

    fn enter_missed_crate(
        &mut self,
        root: &Path,
        limits: WalkLimits,
    ) -> Result<WalkProgress, SourceWalkError> {
        let missed = self.crates.iter().find(|dir| !self.crate_roots.contains(dir)).cloned();
        missed.map_or(Ok(WalkProgress::Complete), |dir| self.enter_crate(root, dir, limits))
    }

    fn enter_crate(
        &mut self,
        root: &Path,
        dir: PathBuf,
        limits: WalkLimits,
    ) -> Result<WalkProgress, SourceWalkError> {
        self.enter_directory(&root.join(&dir), limits)?;
        self.crate_roots.push(dir);
        Ok(WalkProgress::Continue)
    }

    fn finish_directory(
        &mut self,
        root: &Path,
        limits: WalkLimits,
    ) -> Result<WalkProgress, SourceWalkError> {
        match self.frames.pop() {
            Some(_completed) if self.frames.is_empty() => self.enter_missed_crate(root, limits),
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

fn skip_dir(root: &Path, path: &Path) -> bool {
    let name = path.file_name().and_then(|name| name.to_str());
    let skipped = name.is_some_and(|name| name.starts_with('.') || SKIP_DIRS.contains(&name));
    name == Some(".git") || (skipped && !is_below_src(root, path))
}

fn is_foreign_project(root: &Path, path: &Path) -> bool {
    path.join(MANIFEST).is_file() && !is_below_src(root, path)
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
