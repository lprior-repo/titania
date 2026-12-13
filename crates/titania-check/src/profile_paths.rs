use std::path::{Path, PathBuf};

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

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{EXCEPTIONS_PATH, POLICY_PATH, exceptions_file, policy_file};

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
