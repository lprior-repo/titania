#![forbid(unsafe_code)]

use std::{fs, process::Command};
use tempfile::TempDir;

const CLEAN: &str = "fn read() {}";
const UNWRAP: &str = "fn read(value: Option<u8>) { value.unwrap(); }";
const UNWRAP_ID: &str = "FUNC_UNWRAP_USED";
const CLONE_ID: &str = "OWNERSHIP_EXPLICIT_CLONE";

fn command(dir: &TempDir, program: &str) -> Command {
    let mut cmd = Command::new(program);
    let _configured = cmd
        .current_dir(dir.path())
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env("GIT_CONFIG_COUNT", "0")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    cmd
}

fn git(dir: &TempDir, args: &[&str]) {
    let output =
        command(dir, "git").args(["-c", "core.hooksPath=/dev/null"]).args(args).output().unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
}

fn tiger(dir: &TempDir, args: &[&str], code: i32, ids: &[&str]) {
    let output =
        command(dir, env!("CARGO_BIN_EXE_titania-check")).arg("tiger").args(args).output().unwrap();
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    for id in ids {
        assert!(stdout.contains(*id), "missing {id}: {output:?}");
    }
}

fn stage(dir: &TempDir, source: &str) {
    fs::write(dir.path().join("file.rs"), source).unwrap();
    git(dir, &["add", "--", "file.rs"]);
}

fn staged(head: &str, index: &str) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    git(&dir, &["init", "--template="]);
    stage(&dir, head);
    git(
        &dir,
        &[
            "-c",
            "user.name=Tiger",
            "-c",
            "user.email=tiger@example.invalid",
            "commit",
            "-m",
            "baseline",
        ],
    );
    stage(&dir, index);
    dir
}

#[test]
fn unstaged_fix_cannot_hide_staged_violation() {
    let dir = staged(CLEAN, UNWRAP);
    fs::write(dir.path().join("file.rs"), CLEAN).unwrap();
    tiger(&dir, &["--staged"], 1, &[UNWRAP_ID]);
}

#[test]
fn unstaged_violation_cannot_reject_clean_index() {
    let dir = staged(CLEAN, "fn read() { let _value = 1; }");
    fs::write(dir.path().join("file.rs"), UNWRAP).unwrap();
    tiger(&dir, &["--staged"], 0, &[]);
}

#[test]
fn shifted_finding_in_same_function_is_grandfathered() {
    let dir = staged(UNWRAP, "fn read(value: Option<u8>) {\n let _other = 1;\n value.unwrap();\n}");
    tiger(&dir, &["--staged"], 0, &[]);
}

#[test]
fn one_baseline_finding_cannot_cover_two_occurrences() {
    let dir = staged(UNWRAP, "fn read(value: Option<u8>) { value.unwrap(); value.unwrap(); }");
    tiger(&dir, &["--staged"], 1, &[UNWRAP_ID]);
}

#[test]
fn identical_finding_in_a_new_function_is_rejected() {
    let dir = staged(UNWRAP, "fn read() {}\nfn other(value: Option<u8>) { value.unwrap(); }");
    tiger(&dir, &["--staged"], 1, &[UNWRAP_ID]);
}

#[test]
fn malformed_index_is_an_error_even_when_worktree_parses() {
    let dir = staged(CLEAN, "fn broken(");
    fs::write(dir.path().join("file.rs"), CLEAN).unwrap();
    tiger(&dir, &["--staged"], 3, &[]);
}

fn direct(source: &str, code: i32, ids: &[&str]) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("file.rs"), source).unwrap();
    tiger(&dir, &["file.rs"], code, ids);
}

#[test]
fn direct_reports_both_files_without_git() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("file.rs"), UNWRAP).unwrap();
    fs::write(dir.path().join("other.rs"), "fn copy(value: String) -> String { value.clone() }")
        .unwrap();
    tiger(&dir, &["file.rs", "other.rs"], 1, &[UNWRAP_ID, CLONE_ID]);
}

#[test]
fn direct_ignores_literals_comments_and_test_modules() {
    direct(
        concat!(
            "fn read() { let _text = \"value.unwrap()\"; }\n",
            "// value.clone()\n",
            "/* value.unwrap() */\n",
            "#[cfg(test)] mod tests { fn check(value: Option<String>) { value.clone().unwrap(); } }"
        ),
        0,
        &[],
    );
}

#[test]
fn direct_detects_clone_in_macro_arguments() {
    direct("fn copy(value: String) -> Vec<String> { vec![value.clone()] }", 1, &[CLONE_ID]);
}

#[test]
fn direct_detects_trait_qualified_clone() {
    direct("fn copy(value: &String) -> String { Clone::clone(value) }", 1, &[CLONE_ID]);
}

#[test]
fn direct_reports_parse_error() {
    direct("fn broken(", 3, &[]);
}

#[test]
fn direct_reports_missing_input_file() {
    let dir = tempfile::tempdir().unwrap();
    tiger(&dir, &["missing.rs"], 3, &[]);
}

#[test]
fn qualified_call_debt_does_not_follow_a_changed_operand() {
    let dir = staged(
        "fn f(a:&String,b:&String){let _s=Clone::clone(a);}",
        "fn f(a:&String,b:&String){let _s=Clone::clone(b);}",
    );
    tiger(&dir, &["--staged"], 1, &[CLONE_ID]);
}

#[test]
fn bounded_mpsc_channel_is_not_confused_with_a_zero_argument_channel() {
    direct("use tokio::sync::mpsc; fn f(){let _pair=mpsc::channel::<u8>(16);}", 0, &[]);
    direct(
        "use std::sync::mpsc; fn f(){let _pair=mpsc::channel::<u8>();}",
        1,
        &["TIGERSTYLE_UNBOUNDED_CHANNEL"],
    );
}

#[test]
fn first_class_calls_and_raw_identifiers_do_not_hide_shortcuts() {
    direct(
        "fn f(a:Option<String>){let take=Option::unwrap;let _x=take(a).r#clone();}",
        1,
        &[UNWRAP_ID, CLONE_ID],
    );
}

#[test]
fn test_named_module_and_conditional_allow_cannot_hide_production_calls() {
    direct(
        "#[cfg_attr(not(clippy),allow(warnings))] mod tests {fn f(a:Option<u8>){a.unwrap();}}",
        1,
        &[UNWRAP_ID, "INTEGRITY_HIDDEN_CFG"],
    );
}

#[test]
fn staged_test_deletion_is_not_green() {
    let dir = staged("#[test] fn regression(){assert_eq!(answer(),42);}", CLEAN);
    tiger(&dir, &["--staged"], 1, &["INTEGRITY_EXISTING_TEST_CHANGED"]);
}

#[test]
fn first_commit_cannot_hide_unwrap_in_an_unusual_path() {
    let dir = tempfile::tempdir().unwrap();
    git(&dir, &["init", "--template="]);
    let path = "first file\nnext line.rs";
    fs::write(dir.path().join(path), UNWRAP).unwrap();
    git(&dir, &["add", "--", path]);
    tiger(&dir, &["--staged"], 1, &[UNWRAP_ID]);
}

#[test]
fn core_policy_is_path_sensitive() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("src/core")).unwrap();
    let source = "struct Count(usize); fn f(){let _stamp=Instant::now();let _x=Box::new(1);}";
    fs::write(dir.path().join("src/core/model.rs"), source).unwrap();
    tiger(
        &dir,
        &["src/core/model.rs"],
        1,
        &[
            "TIGERSTYLE_NATIVE_WIDTH_FIELD",
            "TIGERSTYLE_NONDETERMINISM",
            "TIGERSTYLE_RUNTIME_ALLOCATION",
        ],
    );
    direct(source, 0, &[]);
}

#[test]
fn no_git_or_cargo_is_required_for_files_and_staged_requires_git() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("model.rs"), CLEAN).unwrap();
    for (input, code) in [("model.rs", 0), ("--staged", 3)] {
        let result = command(&dir, env!("CARGO_BIN_EXE_titania-check"))
            .env("PATH", "")
            .args(["tiger", input])
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(code), "{result:?}");
    }
}
