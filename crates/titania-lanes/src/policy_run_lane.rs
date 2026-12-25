use std::{
    ffi::OsStr,
    io,
    path::{Path, PathBuf, StripPrefixError},
};

use thiserror::Error;

use titania_core::{ManifestStatus, TargetProject, classify_manifest};

use titania_policy::Exception;

use crate::{
    Finding, LaneReport, RuleIdError, SourceWalkError,
    change_scan::{self, ChangeScanError, Trust},
    collect_rust_sources,
    policy_scan::{
        exceptions::{finding_is_excepted, load_exceptions},
        scan_policy_inputs_with_exceptions,
    },
};

const MANIFEST_NAME: &str = "Cargo.toml";
const SKIP_DIRS: &[&str] = &[".beads", ".git", ".moon", ".titania", ".worktrees", "target"];

pub(super) fn run(target: &TargetProject) -> Result<LaneReport, PolicyRunError> {
    let root = target.as_std_path();
    let today = policy_date(target)?;
    let manifests = collect_manifest_paths(root)?;
    let mut report = LaneReport::new();
    let exceptions = load_exceptions(root, &today, &mut report)?;
    scan_policy_inputs_with_exceptions(
        root,
        manifests.iter().map(PathBuf::as_path),
        &exceptions,
        &crate::policy_scan::env_vars::real_env,
        &mut report,
    )?;
    let process_env = process_env_pairs();
    crate::policy_scan::env_vars::scan_env_pairs(
        &mut report,
        process_env.iter().map(|(name, value)| (name.as_str(), value.as_str())),
    )?;
    let mut changes = LaneReport::new();
    let files = [collect_rust_sources(root)?, manifests].concat();
    change_scan::scan(target, &files, &Trust::from_env(), &mut changes)?;
    report.extend_finding(
        changes.findings().iter().filter(|finding| !excepted(finding, &exceptions)).cloned(),
    );
    Ok(report)
}

fn excepted(finding: &Finding, exceptions: &[Exception]) -> bool {
    finding.rule().as_str() != titania_integrity::Rule::ProtectedFile.id()
        && finding_is_excepted(finding, exceptions)
}

fn process_env_pairs() -> Vec<(String, String)> {
    std::env::vars_os()
        .map(|(name, value)| {
            (name.to_string_lossy().into_owned(), value.to_string_lossy().into_owned())
        })
        .collect()
}

pub(super) fn policy_date(_target: &TargetProject) -> Result<String, PolicyRunError> {
    crate::time_util::utc_today().map_err(PolicyRunError::Date)
}

fn collect_manifest_paths(root: &Path) -> Result<Vec<PathBuf>, PolicyRunError> {
    let mut manifests = Vec::new();
    collect_manifest_paths_into(root, root, &mut manifests)?;
    manifests.sort();
    Ok(manifests)
}

fn collect_manifest_paths_into(
    root: &Path,
    dir: &Path,
    manifests: &mut Vec<PathBuf>,
) -> Result<(), PolicyRunError> {
    if dir != root && is_workspace_boundary(&dir.join(MANIFEST_NAME)) {
        return Ok(());
    }
    std::fs::read_dir(dir)
        .map_err(|source| PolicyRunError::ManifestWalk { path: dir.to_path_buf(), source })?
        .try_for_each(|entry| visit_dir_entry(root, dir, entry, manifests))
}

fn visit_dir_entry(
    root: &Path,
    parent: &Path,
    entry: io::Result<std::fs::DirEntry>,
    manifests: &mut Vec<PathBuf>,
) -> Result<(), PolicyRunError> {
    let entry = entry
        .map_err(|source| PolicyRunError::ManifestWalk { path: root.to_path_buf(), source })?;
    let path = entry.path();
    let file_type = entry
        .file_type()
        .map_err(|source| PolicyRunError::ManifestWalk { path: path.clone(), source })?;
    if file_type.is_dir() && !is_skipped_dir(root, parent, &path) {
        return collect_manifest_paths_into(root, &path, manifests);
    }
    if file_type.is_file()
        && entry.file_name() == OsStr::new(MANIFEST_NAME)
        && belongs_to_target_workspace(parent, root, &path)
    {
        push_manifest_path(root, &path, manifests)?;
    }
    Ok(())
}

fn push_manifest_path(
    root: &Path,
    path: &Path,
    manifests: &mut Vec<PathBuf>,
) -> Result<(), PolicyRunError> {
    let relative = path.strip_prefix(root).map_err(|source| {
        PolicyRunError::ManifestOutsideRoot { path: path.to_path_buf(), source }
    })?;
    manifests.push(relative.to_path_buf());
    Ok(())
}

fn is_skipped_dir(root: &Path, parent: &Path, path: &Path) -> bool {
    path.file_name()
        .and_then(OsStr::to_str)
        .is_some_and(|name| name == ".git" || (parent == root && SKIP_DIRS.contains(&name)))
}

fn is_workspace_boundary(manifest_path: &Path) -> bool {
    std::fs::read_to_string(manifest_path)
        .is_ok_and(|content| matches!(classify_manifest(&content), ManifestStatus::Workspace))
}

#[derive(Debug, Error)]
pub(super) enum PolicyRunError {
    #[error("policy UTC date failed: {0}")]
    Date(#[source] crate::time_util::UtcDateError),
    #[error("failed to walk manifests at {path}: {source}")]
    ManifestWalk {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("manifest {path} is outside target root: {source}")]
    ManifestOutsideRoot {
        path: PathBuf,
        #[source]
        source: StripPrefixError,
    },
    #[error("rule id configuration error: {0}")]
    RuleId(#[from] RuleIdError),
    #[error("change review failed: {0}")]
    Change(#[from] ChangeScanError),
    #[error(transparent)]
    Sources(#[from] SourceWalkError),
}

fn belongs_to_target_workspace(parent: &Path, root: &Path, path: &Path) -> bool {
    parent == root || !is_workspace_boundary(path)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::collect_manifest_paths;

    fn write(root: &Path, relative: &str, content: &str) {
        let path = root.join(relative);
        let parent = path.parent().expect("file has a parent");
        std::fs::create_dir_all(parent).expect("create parent");
        std::fs::write(path, content).expect("write file");
    }

    #[test]
    fn manifest_walk_keeps_member_manifests_and_stops_at_boundaries() {
        let root = std::env::temp_dir().join(format!(
            "titania-policy-walk-{}-{}",
            std::process::id(),
            line!()
        ));
        drop(std::fs::remove_dir_all(&root));
        write(&root, "Cargo.toml", "[workspace]\nmembers = [\"crates/a\"]\n");
        write(&root, "notes.txt", "not a manifest");
        write(&root, "crates/a/Cargo.toml", "[package]\nname = \"a\"\n");
        write(&root, "crates/a/src/lib.rs", "");
        write(&root, "target/debug/Cargo.toml", "[package]\nname = \"skipped\"\n");
        write(&root, "nested/Cargo.toml", "[workspace]\n");
        write(&root, "nested/inner/Cargo.toml", "[package]\nname = \"inner\"\n");

        let manifests = collect_manifest_paths(&root).expect("walk succeeds");
        drop(std::fs::remove_dir_all(&root));

        assert_eq!(
            manifests,
            vec![PathBuf::from("Cargo.toml"), PathBuf::from("crates/a/Cargo.toml")]
        );
    }

    #[test]
    fn manifest_walk_does_not_skip_build_named_member_dirs_below_root() {
        let root = std::env::temp_dir().join(format!(
            "titania-policy-walk-nested-{}-{}",
            std::process::id(),
            line!()
        ));
        drop(std::fs::remove_dir_all(&root));
        write(&root, "Cargo.toml", "[workspace]\nmembers = [\"crates/target\"]\n");
        write(&root, "crates/target/Cargo.toml", "[package]\nname = \"target\"\n");
        write(&root, "crates/a/src/.moon/Cargo.toml", "[package]\nname = \"hidden\"\n");
        write(&root, "target/debug/Cargo.toml", "[package]\nname = \"skipped\"\n");

        let manifests = collect_manifest_paths(&root).expect("walk succeeds");
        drop(std::fs::remove_dir_all(&root));

        assert_eq!(
            manifests,
            vec![
                PathBuf::from("Cargo.toml"),
                PathBuf::from("crates/a/src/.moon/Cargo.toml"),
                PathBuf::from("crates/target/Cargo.toml"),
            ]
        );
    }
}
