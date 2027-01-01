#![cfg(unix)]
#![forbid(unsafe_code)]

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    process::{Command, Output},
};
use tempfile::TempDir;

const CLEAN: &str = "fn read() {}";
const BAD: &str = "fn read(value: Option<u8>) { value.unwrap(); }";
const COMMIT: &[&str] = &["commit", "-m", "snapshot"];

struct Repo(TempDir);

impl Repo {
    fn new() -> Self {
        let repo = Self(tempfile::tempdir().unwrap());
        drop(repo.git(&["init", "--template="]));
        drop(repo.git(&["config", "core.hooksPath", ".git/tiger-hooks"]));
        let hooks = repo.0.path().join(".git/tiger-hooks");
        fs::create_dir(&hooks).unwrap();
        let hook = hooks.join("pre-commit");
        fs::write(&hook, "#!/bin/sh\nexec \"$TITANIA_CHECK\" tiger --staged\n").unwrap();
        fs::set_permissions(hook, fs::Permissions::from_mode(0o755)).unwrap();
        fs::create_dir_all(repo.0.path().join("src/core")).unwrap();
        repo
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new("git")
            .current_dir(self.0.path())
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env_remove("GIT_COMMON_DIR")
            .env_remove("GIT_OBJECT_DIRECTORY")
            .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
            .env_remove("GIT_CONFIG_PARAMETERS")
            .env("GIT_CONFIG_COUNT", "0")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("TITANIA_CHECK", env!("CARGO_BIN_EXE_titania-check"))
            .args(["-c", "user.name=Tiger", "-c", "user.email=tiger@example.invalid"])
            .args(args)
            .output()
            .unwrap()
    }

    fn git(&self, args: &[&str]) -> String {
        let output = self.run(args);
        assert!(output.status.success(), "git {args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    }

    fn stage(&self, path: &str, source: &str) {
        fs::write(self.0.path().join(path), source).unwrap();
        drop(self.git(&["add", "--", path]));
    }

    fn reject(&self, ids: &[&str]) {
        let index = self.git(&["ls-files", "--stage"]);
        let output = self.run(COMMIT);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let diagnostics = String::from_utf8_lossy(&output.stderr);
        for id in ids {
            assert!(diagnostics.contains(*id), "missing {id}: {output:?}");
        }
        assert_eq!(self.git(&["ls-files", "--stage"]), index);
    }
}

#[test]
fn hook_commits_only_the_index_despite_opposite_worktree_edits() {
    let repo = Repo::new();
    let file = repo.0.path().join("file.rs");
    repo.stage("file.rs", CLEAN);
    drop(repo.git(COMMIT));
    let head = repo.git(&["rev-parse", "HEAD"]);
    repo.stage("file.rs", BAD);
    fs::write(&file, CLEAN).unwrap();
    repo.reject(&["FUNC_UNWRAP_USED"]);
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(repo.git(&["show", ":file.rs"]), BAD);

    repo.stage("file.rs", "fn fixed() {}");
    let staged = repo.git(&["rev-parse", ":file.rs"]);
    fs::write(&file, BAD).unwrap();
    drop(repo.git(COMMIT));
    assert_eq!(repo.git(&["rev-parse", "HEAD^"]), head);
    assert_eq!(repo.git(&["rev-parse", "HEAD:file.rs"]), staged);
    assert_eq!(fs::read_to_string(file).unwrap(), BAD);
}

#[test]
fn first_commit_reports_both_files_and_leaves_head_unborn() {
    let repo = Repo::new();
    repo.stage("file.rs", BAD);
    repo.stage("other.rs", "fn copy(s: String) -> String { s.clone() }");
    repo.reject(&["FUNC_UNWRAP_USED", "OWNERSHIP_EXPLICIT_CLONE"]);
    assert_eq!(repo.run(&["rev-parse", "--verify", "--quiet", "HEAD"]).status.code(), Some(1));
}

#[test]
fn rejects_extend_from_within() {
    let repo = Repo::new();
    repo.stage("src/lib.rs", "fn duplicate(v: &mut Vec<String>) { v.extend_from_within(..); }");
    repo.reject(&["OWNERSHIP_EXPLICIT_CLONE"]);
}

#[test]
fn rejects_compound_core_assertion() {
    let repo = Repo::new();
    repo.stage("src/core/mod.rs", "fn check(a: bool, b: bool) { assert!(a && b); }");
    repo.reject(&["TIGERSTYLE_COMPOUND_ASSERT"]);
}

#[test]
fn rejects_direct_core_recursion() {
    let repo = Repo::new();
    repo.stage("src/core/mod.rs", "fn recurse() { recurse(); }");
    repo.reject(&["TIGERSTYLE_RECURSION"]);
}

#[test]
fn rejects_unbounded_loop_outside_core() {
    let repo = Repo::new();
    repo.stage("src/lib.rs", "fn spin() { loop {} }");
    repo.reject(&["BOUNDED_EXECUTION_UNBOUNDED_LOOP"]);
}

#[test]
fn flat_domain_checks_only_the_assertion_predicate() {
    let repo = Repo::new();
    let file = "src/domain.rs";
    repo.stage(file, r#"fn check(a:bool,b:bool){assert!(a,"{}",a || b);}"#);
    drop(repo.git(COMMIT));
    repo.stage(file, "fn check(a:bool,b:bool){assert!(!(a || b));}");
    repo.reject(&["TIGERSTYLE_COMPOUND_ASSERT"]);
}

#[test]
fn method_recursion_checks_the_receiver_and_not_just_the_name() {
    let repo = Repo::new();
    let file = "src/core.rs";
    repo.stage(file, "struct Node; impl Node {fn visit(&self, other: &Other){other.visit();}}");
    drop(repo.git(COMMIT));
    repo.stage(file, "struct Node; impl Node {fn visit(&self){self.visit();}}");
    repo.reject(&["TIGERSTYLE_RECURSION"]);
    repo.stage(file, "struct Node; impl Node {fn visit(){Self::visit();}}");
    repo.reject(&["TIGERSTYLE_RECURSION"]);
}

#[test]
fn capped_ranges_and_while_let_are_not_unbounded_loops() {
    let repo = Repo::new();
    repo.stage("src/lib.rs","fn work(it:&mut impl Iterator<Item=u8>){while let Some(v) = it.next(){use_value(v);} for v in (0..).take(7){use_value(v);}}");
    drop(repo.git(COMMIT));
    repo.stage("src/lib.rs", "fn work(){for value in (0..) {use_value(value);}}");
    repo.reject(&["TIGERSTYLE_UNBOUNDED_ITERATION"]);
    repo.stage("src/lib.rs", "fn work(){while busy(){tick();}}");
    repo.reject(&["BOUNDED_EXECUTION_UNBOUNDED_LOOP"]);
}

#[test]
fn partial_commit_uses_the_commit_index_not_unrelated_staged_changes() {
    let repo = Repo::new();
    repo.stage("first.rs", CLEAN);
    repo.stage("other.rs", CLEAN);
    drop(repo.git(COMMIT));
    repo.stage("other.rs", BAD);
    let first = "fn repaired() {}";
    fs::write(repo.0.path().join("first.rs"), first).unwrap();
    drop(repo.git(&["commit", "-m", "only first", "--only", "--", "first.rs"]));
    assert_eq!(repo.git(&["show", "HEAD:first.rs"]), first);
    assert_eq!(repo.git(&["show", "HEAD:other.rs"]), CLEAN);
    assert_eq!(repo.git(&["show", ":other.rs"]), BAD);
    repo.reject(&["FUNC_UNWRAP_USED"]);
}

#[test]
fn staging_an_oversized_file_rejects_the_commit_without_hanging_git() {
    let repo = Repo::new();
    repo.stage("src/lib.rs", &" ".repeat(8 * 1024 * 1024 + 1));
    repo.reject(&["exceeds 8388608 bytes"]);
}

#[test]
fn symlink_to_a_source_is_not_accepted_as_a_regular_blob() {
    let repo = Repo::new();
    std::os::unix::fs::symlink("target.rs", repo.0.path().join("src/core.rs")).unwrap();
    drop(repo.git(&["add", "--", "src/core.rs"]));
    repo.reject(&["expected regular staged source"]);
}
