use std::{
    fs, io,
    path::{Path, PathBuf},
};

use crate::report_io::{MAX_INPUT_BYTES, read_capped};

pub(crate) use titania_lanes::policy_scan::exceptions::EXCEPTIONS_PATH;

pub(crate) const POLICY_PATH: &str = ".titania/profiles/strict-ai/policy.toml";

#[must_use]
pub(crate) fn policy_file(root: &Path) -> PathBuf {
    root.join(POLICY_PATH)
}

#[must_use]
pub(crate) fn exceptions_file(root: &Path) -> PathBuf {
    root.join(EXCEPTIONS_PATH)
}

pub(crate) fn read_optional(path: &Path) -> io::Result<Option<String>> {
    match fs::metadata(path) {
        Ok(target) if target.is_file() => read_capped(path, MAX_INPUT_BYTES).map(Some),
        Ok(_) => Err(io::Error::new(io::ErrorKind::InvalidInput, "not a regular file")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

pub(crate) fn ensure_inside(root: &Path, path: &Path) -> io::Result<()> {
    let real_root = fs::canonicalize(root)?;
    let stays = |dir: &Path| fs::canonicalize(dir).is_ok_and(|real| real.starts_with(&real_root));
    let mut linked = path.ancestors().skip(1).take_while(|dir| *dir != root);
    if linked.any(|dir| dir.is_symlink() && !stays(dir)) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "a folder on the path is a symbolic link that leaves the workspace",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path};

    use super::{
        EXCEPTIONS_PATH, POLICY_PATH, ensure_inside, exceptions_file, policy_file, read_optional,
    };

    #[test]
    fn a_folder_is_not_a_profile_file_and_an_absent_file_is_none() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(read_optional(&dir.path().join("absent")).expect("absent"), None);
        let error = read_optional(dir.path()).expect_err("folder");
        assert_eq!(error.to_string(), "not a regular file");
    }

    #[cfg(unix)]
    #[test]
    fn only_a_link_that_leaves_the_workspace_is_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("root");
        fs::create_dir_all(root.join("shared")).expect("root");
        assert!(ensure_inside(&root, &exceptions_file(&root)).is_ok());
        std::os::unix::fs::symlink(root.join("shared"), root.join(".titania")).expect("inner");
        assert!(ensure_inside(&root, &exceptions_file(&root)).is_ok());
        fs::remove_file(root.join(".titania")).expect("unlink");
        std::os::unix::fs::symlink(dir.path(), root.join(".titania")).expect("outer");
        assert!(ensure_inside(&root, &exceptions_file(&root)).is_err());
    }

    #[test]
    fn profile_paths_match_v1_spec_locations() {
        assert_eq!(POLICY_PATH, ".titania/profiles/strict-ai/policy.toml");
        assert_eq!(EXCEPTIONS_PATH, ".titania/profiles/strict-ai/exceptions.toml");
    }

    #[test]
    fn profile_files_resolve_under_workspace_root() {
        let root = Path::new("/repo");
        assert_eq!(policy_file(root), Path::new("/repo/.titania/profiles/strict-ai/policy.toml"));
        assert_eq!(
            exceptions_file(root),
            Path::new("/repo/.titania/profiles/strict-ai/exceptions.toml")
        );
    }

    #[test]
    fn profile_files_share_one_parent_directory() {
        let root = Path::new("/repo");
        assert_eq!(policy_file(root).parent(), exceptions_file(root).parent());
    }
}
