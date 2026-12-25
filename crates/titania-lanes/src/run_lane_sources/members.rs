use std::{
    collections::BTreeSet,
    path::{Component, Path, PathBuf},
};

use toml_edit::{DocumentMut, Item, TableLike};

use super::{MANIFEST, SourceWalkError};

const DEPENDENCY_TABLES: &[&str] = &[
    "dependencies",
    "dev-dependencies",
    "dev_dependencies",
    "build-dependencies",
    "build_dependencies",
];

#[derive(Debug, Default)]
struct WorkspaceLists {
    members: Vec<String>,
    excluded: Vec<String>,
}

impl WorkspaceLists {
    fn of(document: &DocumentMut) -> Self {
        let workspace = document.get("workspace").and_then(Item::as_table_like);
        workspace.map_or_else(Self::default, |table| Self {
            members: string_array(table, "members"),
            excluded: string_array(table, "exclude"),
        })
    }

    fn excludes(&self, dir: &Path) -> bool {
        is_under(dir, &self.excluded) && !is_under(dir, &self.members)
    }
}

pub(super) fn workspace_crates(root: &Path) -> Result<BTreeSet<PathBuf>, SourceWalkError> {
    let mut found = BTreeSet::new();
    let Some(document) = load_manifest(&root.join(MANIFEST))? else {
        return Ok(found);
    };
    let lists = WorkspaceLists::of(&document);
    let mut pending = path_dependencies(Path::new(""), &document);
    let expanded = lists.members.iter().map(|pattern| expand(root, pattern));
    pending.extend(expanded.collect::<Result<Vec<_>, _>>()?.concat());
    while let Some(dir) = pending.pop() {
        let wanted = !found.contains(&dir) && !lists.excludes(&dir);
        let manifest =
            wanted.then(|| load_manifest(&root.join(&dir).join(MANIFEST))).transpose()?;
        let manifest = manifest.flatten();
        pending.extend(manifest.iter().flat_map(|manifest| path_dependencies(&dir, manifest)));
        found.extend(manifest.map(|_| dir));
    }
    Ok(found)
}

fn load_manifest(path: &Path) -> Result<Option<DocumentMut>, SourceWalkError> {
    if !path.is_file() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(path).map_err(|source| manifest_error(path, &source))?;
    text.parse().map(Some).map_err(|source: toml_edit::TomlError| manifest_error(path, &source))
}

fn manifest_error(path: &Path, source: &dyn std::fmt::Display) -> SourceWalkError {
    SourceWalkError::Manifest { path: path.to_path_buf(), message: source.to_string() }
}

fn string_array(table: &dyn TableLike, key: &str) -> Vec<String> {
    table.get(key).and_then(Item::as_array).map_or_else(Vec::new, |array| {
        array.iter().filter_map(|value| value.as_str().map(str::to_owned)).collect()
    })
}

fn path_dependencies(dir: &Path, document: &DocumentMut) -> Vec<PathBuf> {
    let root: &dyn TableLike = document.as_table();
    let workspace = root.get("workspace").and_then(Item::as_table_like);
    let targets = root.get("target").and_then(Item::as_table_like);
    let targets = targets.into_iter().flat_map(TableLike::iter);
    std::iter::once(root)
        .chain(workspace)
        .chain(targets.filter_map(|(_, target)| target.as_table_like()))
        .flat_map(dependency_paths)
        .filter_map(|path| normalized(&dir.join(path)))
        .collect()
}

fn dependency_paths(table: &dyn TableLike) -> Vec<&str> {
    DEPENDENCY_TABLES
        .iter()
        .filter_map(|name| table.get(name).and_then(Item::as_table_like))
        .flat_map(TableLike::iter)
        .filter_map(|(_, dependency)| dependency.as_table_like()?.get("path")?.as_str())
        .collect()
}

fn normalized(path: &Path) -> Option<PathBuf> {
    path.components().try_fold(PathBuf::new(), |mut clean, part| match part {
        Component::Normal(name) => {
            clean.push(name);
            Some(clean)
        }
        Component::CurDir => Some(clean),
        Component::ParentDir => clean.pop().then_some(clean),
        Component::RootDir | Component::Prefix(_) => None,
    })
}

fn is_under(dir: &Path, folders: &[String]) -> bool {
    folders
        .iter()
        .filter_map(|folder| normalized(Path::new(folder)))
        .any(|folder| dir.starts_with(folder))
}

fn expand(root: &Path, pattern: &str) -> Result<Vec<PathBuf>, SourceWalkError> {
    let segments = pattern.split('/').filter(|segment| !segment.is_empty());
    segments.into_iter().try_fold(vec![PathBuf::new()], |dirs, segment| match segment {
        "**" => with_descendants(root, dirs),
        glob if glob.contains(['*', '?', '[']) => matching_children(root, &dirs, glob),
        name => Ok(dirs.iter().filter_map(|dir| normalized(&dir.join(name))).collect()),
    })
}

fn matching_children(
    root: &Path,
    dirs: &[PathBuf],
    glob: &str,
) -> Result<Vec<PathBuf>, SourceWalkError> {
    let matches = |dir: &PathBuf| {
        dir.file_name().is_some_and(|name| segment_matches(glob, &name.to_string_lossy()))
    };
    child_dirs(root, dirs).map(|children| children.into_iter().filter(matches).collect())
}

fn with_descendants(root: &Path, dirs: Vec<PathBuf>) -> Result<Vec<PathBuf>, SourceWalkError> {
    let mut found = dirs.clone();
    let mut pending = dirs;
    while let Some(dir) = pending.pop() {
        let mut children = child_dirs(root, &[dir])?;
        children.retain(|child| !root.join(child).is_symlink());
        found.extend_from_slice(&children);
        pending.extend(children);
    }
    Ok(found)
}

fn child_dirs(root: &Path, dirs: &[PathBuf]) -> Result<Vec<PathBuf>, SourceWalkError> {
    let present = dirs.iter().filter(|dir| root.join(dir).is_dir());
    let children = present.map(|dir| folders_in(root, dir)).collect::<Result<Vec<_>, _>>()?;
    Ok(children.concat())
}

fn folders_in(root: &Path, dir: &Path) -> Result<Vec<PathBuf>, SourceWalkError> {
    let path = root.join(dir);
    let entries = std::fs::read_dir(&path)
        .and_then(Iterator::collect::<Result<Vec<_>, _>>)
        .map_err(|source| SourceWalkError::ReadDir { path, source })?;
    let folders = entries.into_iter().filter(|entry| entry.path().is_dir());
    Ok(folders.map(|entry| dir.join(entry.file_name())).collect())
}

fn segment_matches(pattern: &str, segment: &str) -> bool {
    if pattern.contains(['?', '[']) {
        return true;
    }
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
