use crate::{Change, Rule, Violation};

const PROTECTED_FOLDERS: &[(&str, &str)] = &[
    (".titania", "exceptions and baselines"),
    (".moon", "build pipeline config"),
    (".cargo", "cargo config"),
    (".config", "tool config"),
    (".github", "CI workflow"),
    (".git", "git metadata"),
    ("supply-chain", "supply-chain policy"),
    (".agents", "agent instructions"),
    (".claude", "agent instructions"),
    (".codex", "agent instructions"),
];

const SCRIPT_FOLDER: &[(&str, &str)] = &[("scripts", "gate script")];

const PROTECTED_FILES: &[(&str, &str)] = &[
    ("clippy.toml", "lint policy"),
    (".clippy.toml", "lint policy"),
    ("rustfmt.toml", "lint policy"),
    (".rustfmt.toml", "lint policy"),
    ("sgconfig.yml", "lint policy"),
    ("sgconfig.yaml", "lint policy"),
    ("deny.toml", "supply-chain policy"),
    (".deny.toml", "supply-chain policy"),
    ("audit.toml", "supply-chain policy"),
    ("rust-toolchain", "toolchain pin"),
    ("rust-toolchain.toml", "toolchain pin"),
    ("nextest.toml", "test tool config"),
    ("mutants.toml", "test tool config"),
    (".gitattributes", "git metadata"),
    (".gitmodules", "git metadata"),
    (".gitignore", "ignore list"),
    (".ignore", "ignore list"),
    (".rgignore", "ignore list"),
    ("proof_obligations.yaml", "proof obligations"),
    ("dylint.toml", "lint policy"),
    ("kani.toml", "proof tool config"),
    ("agents.md", "agent instructions"),
    ("claude.md", "agent instructions"),
];

fn components(path: &str) -> Vec<String> {
    path.split(['/', '\\'])
        .map(|part| part.trim().to_lowercase())
        .filter(|part| !part.is_empty() && part != ".")
        .collect()
}

fn lookup(table: &[(&str, &'static str)], key: &str) -> Option<&'static str> {
    table.iter().find(|(entry, _)| *entry == key).map(|(_, kind)| *kind)
}

fn protected_kind(path: &str) -> Option<&'static str> {
    let parts = components(path);
    let (name, folders) = parts.split_last()?;
    parts
        .iter()
        .find_map(|part| lookup(PROTECTED_FOLDERS, part))
        .or_else(|| {
            let outside_source = folders.iter().take_while(|folder| *folder != "src");
            outside_source.into_iter().find_map(|folder| lookup(SCRIPT_FOLDER, folder))
        })
        .or_else(|| lookup(PROTECTED_FILES, name))
}

const fn verb(change: &Change<'_>) -> &'static str {
    match (change.before, change.after) {
        (None, _) => "adds",
        (_, None) => "deletes",
        _ => "edits",
    }
}

#[must_use]
pub fn review(change: &Change<'_>) -> Vec<Violation> {
    if change.before == change.after {
        return Vec::new();
    }
    let path = change.path;
    protected_kind(path).map_or_else(Vec::new, |kind| {
        let action = verb(change);
        let message = format!(
            "This change {action} the {kind} at {path}; it needs approval from the person who owns the policy, so undo the change to {path}."
        );
        vec![Violation::new(Rule::ProtectedFile, path, 0, message)]
    })
}

#[cfg(test)]
mod tests {
    use super::review;
    use crate::{Change, Rule, Violation};

    fn edit(path: &str) -> Vec<Violation> {
        review(&Change { path, before: Some("old"), after: Some("new") })
    }

    fn add(path: &str) -> Vec<Violation> {
        review(&Change { path, before: None, after: Some("new") })
    }

    fn delete(path: &str) -> Vec<Violation> {
        review(&Change { path, before: Some("old"), after: None })
    }

    fn flagged(path: &str, verb: &str, kind: &str) -> Vec<Violation> {
        vec![Violation::new(
            Rule::ProtectedFile,
            path,
            0,
            format!(
                "This change {verb} the {kind} at {path}; it needs approval from the person who owns the policy, so undo the change to {path}."
            ),
        )]
    }

    #[test]
    fn a_file_that_replaces_a_protected_folder_is_flagged() {
        assert_eq!(add(".titania"), flagged(".titania", "adds", "exceptions and baselines"));
        assert_eq!(
            edit("docs/AGENTS.md"),
            flagged("docs/AGENTS.md", "edits", "agent instructions")
        );
    }

    #[test]
    fn editing_clippy_toml_at_root_is_flagged_as_lint_policy() {
        assert_eq!(edit("clippy.toml"), flagged("clippy.toml", "edits", "lint policy"));
    }

    #[test]
    fn adding_a_github_workflow_is_flagged_as_ci_workflow() {
        assert_eq!(
            add(".github/workflows/ci.yml"),
            flagged(".github/workflows/ci.yml", "adds", "CI workflow")
        );
    }

    #[test]
    fn deleting_gitignore_is_flagged_as_ignore_list() {
        assert_eq!(delete(".gitignore"), flagged(".gitignore", "deletes", "ignore list"));
    }

    #[test]
    fn every_listed_file_name_is_flagged_at_any_depth() {
        let table = [
            ("crates/a/clippy.toml", "lint policy"),
            ("crates/a/.clippy.toml", "lint policy"),
            ("crates/a/rustfmt.toml", "lint policy"),
            ("crates/a/.rustfmt.toml", "lint policy"),
            ("crates/a/sgconfig.yml", "lint policy"),
            ("crates/a/sgconfig.yaml", "lint policy"),
            ("crates/a/deny.toml", "supply-chain policy"),
            ("crates/a/.deny.toml", "supply-chain policy"),
            ("crates/a/audit.toml", "supply-chain policy"),
            ("crates/a/rust-toolchain", "toolchain pin"),
            ("crates/a/rust-toolchain.toml", "toolchain pin"),
            ("crates/a/nextest.toml", "test tool config"),
            ("crates/a/mutants.toml", "test tool config"),
            ("crates/a/.gitattributes", "git metadata"),
            ("crates/a/.gitmodules", "git metadata"),
            ("crates/a/.gitignore", "ignore list"),
            ("crates/a/.ignore", "ignore list"),
            ("crates/a/.rgignore", "ignore list"),
            ("crates/a/proof_obligations.yaml", "proof obligations"),
        ];
        for (path, kind) in table {
            assert_eq!(edit(path), flagged(path, "edits", kind), "path {path}");
        }
    }

    #[test]
    fn folder_components_are_protected_at_any_depth() {
        assert_eq!(
            edit(".titania/baseline.json"),
            flagged(".titania/baseline.json", "edits", "exceptions and baselines")
        );
        assert_eq!(
            edit("crates/a/.moon/workspace.yml"),
            flagged("crates/a/.moon/workspace.yml", "edits", "build pipeline config")
        );
        assert_eq!(
            edit(".cargo/config.toml"),
            flagged(".cargo/config.toml", "edits", "cargo config")
        );
        assert_eq!(
            delete(".git/hooks/pre-commit"),
            flagged(".git/hooks/pre-commit", "deletes", "git metadata")
        );
        assert_eq!(
            edit("supply-chain/imports.lock"),
            flagged("supply-chain/imports.lock", "edits", "supply-chain policy")
        );
    }

    #[test]
    fn scripts_folder_is_a_gate_script_at_any_depth() {
        assert_eq!(add("scripts/gate.sh"), flagged("scripts/gate.sh", "adds", "gate script"));
        assert_eq!(
            edit("tools/Scripts/run.sh"),
            flagged("tools/Scripts/run.sh", "edits", "gate script")
        );
        assert_eq!(edit("crates/a/src/scripts/mod.rs"), Vec::new());
    }

    #[test]
    fn config_folder_wins_over_the_file_name_rule() {
        assert_eq!(
            edit(".config/nextest.toml"),
            flagged(".config/nextest.toml", "edits", "tool config")
        );
    }

    #[test]
    fn backslashes_leading_dot_slash_case_and_parent_hops_are_normalised() {
        assert_eq!(
            edit(".\\crates\\x\\.Titania\\gate.json"),
            flagged(".\\crates\\x\\.Titania\\gate.json", "edits", "exceptions and baselines")
        );
        assert_eq!(
            edit("././/rust-toolchain.toml"),
            flagged("././/rust-toolchain.toml", "edits", "toolchain pin")
        );
        assert_eq!(edit("RUSTFMT.TOML"), flagged("RUSTFMT.TOML", "edits", "lint policy"));
        assert_eq!(
            edit("crates/../.github/x.yml"),
            flagged("crates/../.github/x.yml", "edits", "CI workflow")
        );
        assert_eq!(edit(" .github /ci.yml"), flagged(" .github /ci.yml", "edits", "CI workflow"));
    }

    #[test]
    fn look_alikes_are_not_flagged() {
        for path in [
            "src/clippy.rs",
            "docs/deny.toml.md",
            "src/config/mod.rs",
            "crates/x/src/cargo.rs",
            "docs/rust-toolchain-notes.md",
            "src/gitignore.rs",
            "docs/.github-notes/readme.md",
            "crates/titania-integrity/src/protected.rs",
            "crates/titania-integrity/src/rule.rs",
        ] {
            assert!(edit(path).is_empty(), "unexpected flag for {path}");
        }
    }

    #[test]
    fn cargo_manifest_and_lock_are_not_flagged_outside_protected_folders() {
        assert!(edit("Cargo.toml").is_empty());
        assert!(edit("Cargo.lock").is_empty());
        assert!(edit("crates/a/Cargo.lock").is_empty());
    }

    #[test]
    fn unchanged_protected_file_is_not_flagged() {
        let unchanged = Change { path: "clippy.toml", before: Some("x"), after: Some("x") };
        assert!(review(&unchanged).is_empty());
        let absent = Change { path: "clippy.toml", before: None, after: None };
        assert!(review(&absent).is_empty());
    }
}
