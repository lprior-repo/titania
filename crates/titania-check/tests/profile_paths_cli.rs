use std::{fs, path::Path, process::Command};

use tempfile::tempdir;

const PROFILE_DIR: &str = ".titania/profiles/strict-ai";
const CANONICAL_POLICY: &str = ".titania/profiles/strict-ai/policy.toml";
const CANONICAL_EXCEPTIONS: &str = ".titania/profiles/strict-ai/exceptions.toml";
const LEGACY_EXCEPTIONS: &str = ".titania/exceptions.toml";
const LEGACY_POLICY: &str = ".titania/policy.toml";

const VALID_POLICY: &str = "[lints]\n\n[thresholds]\n\n[architecture]\ncore_dirs = [\"src/core\", \"src/domain\"]\ninfra_crates = [\"tokio\"]\n\n[supply_chain]\n";

const ACTIVE_EXCEPTION: &str = "[[exceptions]]\nrule_id = \"BYPASS_ALLOW_ATTR\"\npath = \"src/lib.rs\"\nowner = \"alice\"\nreason = \"migration window\"\nreview = \"PR-1\"\nexpires_on = \"2099-12-31\"\n";

const EXPIRED_EXCEPTION: &str = "\n[[exceptions]]\nrule_id = \"BYPASS_UNSAFE_CODE\"\npath = \"src/old.rs\"\nowner = \"bob\"\nreason = \"old\"\nreview = \"PR-2\"\nexpires_on = \"2020-01-01\"\n";

fn titania_bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_titania-check"))
}

fn write_profile_file(root: &Path, relative: &str, content: &str) {
    fs::create_dir_all(root.join(PROFILE_DIR)).expect("profile dir");
    fs::write(root.join(relative), content).expect("profile file");
}

fn write_clean_edit_workspace(root: &Path) {
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .expect("manifest");
    fs::create_dir_all(root.join("src")).expect("src dir");
    fs::write(root.join("src/lib.rs"), "pub fn ok() -> u32 { 1 }\n").expect("lib");
    let out_dir = root.join(".titania/out/edit");
    fs::create_dir_all(&out_dir).expect("out dir");
    let lanes = [
        ("Fmt", "fmt"),
        ("Compile", "compile"),
        ("Clippy", "clippy"),
        ("AstGrep", "ast-grep"),
        ("Dylint", "dylint"),
        ("PanicScan", "panic-scan"),
        ("PolicyScan", "policy-scan"),
    ];
    for (lane, stem) in lanes {
        let json = format!(
            r#"{{"lane":"{lane}","outcome":{{"Clean":{{"evidence":{{"command":{{"executable":"titania-check","argv":["titania-check","run-lane","{stem}"]}},"tool_version":"embedded-test","exit_status":{{"Exited":{{"code":0}}}},"parsed_result_digest":"0000000000000000000000000000000000000000000000000000000000000000"}}}}}}}}"#,
        );
        fs::write(out_dir.join(format!("{stem}.json")), json).expect("artifact");
    }
}

fn policy_audit_json(root: &Path) -> serde_json::Value {
    let out = titania_bin()
        .current_dir(root)
        .args(["policy-audit", "--emit", "json"])
        .output()
        .expect("run policy-audit");
    assert_eq!(out.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).expect("policy-audit json")
}

fn init_exception_write(root: &Path) -> std::process::Output {
    titania_bin()
        .current_dir(root)
        .args([
            "init-exception",
            "--rule",
            "BYPASS_ALLOW_ATTR",
            "--path",
            "src/lib.rs",
            "--owner",
            "alice",
            "--reason",
            "migration window",
            "--review",
            "PR-42",
            "--days",
            "30",
            "--write",
        ])
        .output()
        .expect("run init-exception")
}

#[test]
fn policy_audit_counts_exceptions_at_canonical_profile_path() {
    let tmp = tempdir().expect("tempdir");
    write_profile_file(tmp.path(), CANONICAL_EXCEPTIONS, ACTIVE_EXCEPTION);

    let report = policy_audit_json(tmp.path());

    assert_eq!(report["active_exception_count"].as_u64(), Some(1));
}

#[test]
fn policy_audit_ignores_legacy_titania_root_files() {
    let tmp = tempdir().expect("tempdir");
    fs::create_dir_all(tmp.path().join(".titania")).expect("titania dir");
    fs::write(tmp.path().join(LEGACY_EXCEPTIONS), ACTIVE_EXCEPTION).expect("legacy exceptions");
    fs::write(tmp.path().join(LEGACY_POLICY), "not = [valid").expect("legacy policy");

    let report = policy_audit_json(tmp.path());

    assert_eq!(report["active_exception_count"].as_u64(), Some(0));
}

#[test]
fn policy_audit_rejects_invalid_canonical_policy_profile() {
    let tmp = tempdir().expect("tempdir");
    write_profile_file(tmp.path(), CANONICAL_POLICY, "[lints]\n");

    let out = titania_bin()
        .current_dir(tmp.path())
        .args(["policy-audit", "--emit", "json"])
        .output()
        .expect("run policy-audit");

    assert_eq!(out.status.code(), Some(2), "stdout: {}", String::from_utf8_lossy(&out.stdout));
}

#[test]
fn policy_audit_digest_matches_aggregate_receipt_policy_digest() {
    let tmp = tempdir().expect("tempdir");
    write_clean_edit_workspace(tmp.path());
    write_profile_file(tmp.path(), CANONICAL_POLICY, VALID_POLICY);
    write_profile_file(tmp.path(), CANONICAL_EXCEPTIONS, ACTIVE_EXCEPTION);
    fs::write(tmp.path().join("clippy.toml"), "too-many-lines-threshold = 60\n").expect("clippy");
    fs::write(tmp.path().join("deny.toml"), "[advisories]\n").expect("deny");

    let aggregate = titania_bin()
        .current_dir(tmp.path())
        .args(["aggregate", "--scope", "edit", "--emit", "json"])
        .output()
        .expect("run aggregate");
    assert_eq!(
        aggregate.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&aggregate.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&aggregate.stdout).expect("report");
    assert_eq!(report["variant"].as_str(), Some("Pass"));
    let receipt_digest = report["receipt"]["policy_digest"].as_str().expect("receipt digest");

    let audit = policy_audit_json(tmp.path());

    assert_eq!(audit["policy_digest"].as_str(), Some(receipt_digest));
    assert_eq!(audit["active_exception_count"].as_u64(), Some(1));
}

#[test]
fn init_exception_write_lands_at_canonical_path_and_policy_audit_sees_it() {
    let tmp = tempdir().expect("tempdir");

    let out = init_exception_write(tmp.path());
    assert_eq!(out.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&out.stderr));

    let written = fs::read_to_string(tmp.path().join(CANONICAL_EXCEPTIONS)).expect("canonical");
    assert!(written.contains("rule_id = \"BYPASS_ALLOW_ATTR\""), "written: {written}");
    assert!(!tmp.path().join(LEGACY_EXCEPTIONS).exists());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains(CANONICAL_EXCEPTIONS), "stdout: {stdout}");

    let audit = policy_audit_json(tmp.path());
    assert_eq!(audit["active_exception_count"].as_u64(), Some(1));
    assert_eq!(audit["expiring_soon"].as_array().map(Vec::len), Some(0));
}

#[test]
fn init_exception_write_appends_to_existing_canonical_file() {
    let tmp = tempdir().expect("tempdir");
    write_profile_file(tmp.path(), CANONICAL_EXCEPTIONS, ACTIVE_EXCEPTION);

    let out = init_exception_write(tmp.path());
    assert_eq!(out.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&out.stderr));

    let audit = policy_audit_json(tmp.path());
    assert_eq!(audit["active_exception_count"].as_u64(), Some(2));
}

#[test]
fn prune_exceptions_write_rewrites_canonical_file() {
    let tmp = tempdir().expect("tempdir");
    let content = format!("{ACTIVE_EXCEPTION}{EXPIRED_EXCEPTION}");
    write_profile_file(tmp.path(), CANONICAL_EXCEPTIONS, &content);

    let out = titania_bin()
        .current_dir(tmp.path())
        .args(["prune-exceptions", "--emit", "json", "--write"])
        .output()
        .expect("run prune-exceptions");
    assert_eq!(out.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).expect("prune json");
    assert_eq!(report["kept_count"].as_u64(), Some(1));
    assert_eq!(report["removed_count"].as_u64(), Some(1));

    let pruned = fs::read_to_string(tmp.path().join(CANONICAL_EXCEPTIONS)).expect("canonical");
    assert!(pruned.contains("BYPASS_ALLOW_ATTR"), "pruned: {pruned}");
    assert!(!pruned.contains("BYPASS_UNSAFE_CODE"), "pruned: {pruned}");
    assert!(!tmp.path().join(LEGACY_EXCEPTIONS).exists());

    let audit = policy_audit_json(tmp.path());
    assert_eq!(audit["active_exception_count"].as_u64(), Some(1));
}

#[test]
fn prune_exceptions_without_write_leaves_canonical_file_untouched() {
    let tmp = tempdir().expect("tempdir");
    let content = format!("{ACTIVE_EXCEPTION}{EXPIRED_EXCEPTION}");
    write_profile_file(tmp.path(), CANONICAL_EXCEPTIONS, &content);

    let out = titania_bin()
        .current_dir(tmp.path())
        .args(["prune-exceptions", "--emit", "json"])
        .output()
        .expect("run prune-exceptions");
    assert_eq!(out.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).expect("prune json");
    assert_eq!(report["removed_count"].as_u64(), Some(1));

    let after = fs::read_to_string(tmp.path().join(CANONICAL_EXCEPTIONS)).expect("canonical");
    assert_eq!(after, content);
}

#[test]
fn prune_exceptions_write_without_exceptions_file_is_a_clean_noop() {
    let tmp = tempdir().expect("tempdir");

    let out = titania_bin()
        .current_dir(tmp.path())
        .args(["prune-exceptions", "--emit", "json", "--write"])
        .output()
        .expect("run prune-exceptions");

    assert_eq!(out.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).expect("prune json");
    assert_eq!(report["kept_count"].as_u64(), Some(0));
    assert_eq!(report["removed_count"].as_u64(), Some(0));
    assert!(!tmp.path().join(CANONICAL_EXCEPTIONS).exists());
    assert!(!tmp.path().join(".titania").exists());
}

#[test]
fn prune_exceptions_write_with_nothing_expired_keeps_file_bytes() {
    let tmp = tempdir().expect("tempdir");
    let content = format!("# header kept verbatim\n{ACTIVE_EXCEPTION}");
    write_profile_file(tmp.path(), CANONICAL_EXCEPTIONS, &content);

    let out = titania_bin()
        .current_dir(tmp.path())
        .args(["prune-exceptions", "--write"])
        .output()
        .expect("run prune-exceptions");

    assert_eq!(out.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let after = fs::read_to_string(tmp.path().join(CANONICAL_EXCEPTIONS)).expect("canonical");
    assert_eq!(after, content);
}

fn profile_dir_entries(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(root.join(PROFILE_DIR))
        .expect("profile dir")
        .map(|entry| entry.expect("dir entry").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn assert_init_exception_refused(existing: &str, needle: &str) {
    let tmp = tempdir().expect("tempdir");
    write_profile_file(tmp.path(), CANONICAL_EXCEPTIONS, existing);

    let out = init_exception_write(tmp.path());

    assert_eq!(
        out.status.code(),
        Some(2),
        "stdout: {} stderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.starts_with("PolicyError: "), "stdout: {stdout}");
    assert!(stdout.contains(needle), "stdout: {stdout}");
    assert!(!stdout.contains("Appended exception entry"), "stdout: {stdout}");
    let after = fs::read_to_string(tmp.path().join(CANONICAL_EXCEPTIONS)).expect("canonical");
    assert_eq!(after, existing, "a refused write must leave the file untouched");
    assert_eq!(profile_dir_entries(tmp.path()), vec![String::from("exceptions.toml")]);
}

#[test]
fn init_exception_write_refuses_malformed_existing_file() {
    assert_init_exception_refused("exceptions = [\n", "POLICY_EXCEPTION_PARSE_ERROR");
}

#[test]
fn init_exception_write_refuses_entry_that_breaks_the_combined_file() {
    assert_init_exception_refused("exceptions = []\n", "POLICY_EXCEPTION_PARSE_ERROR");
}

#[test]
fn init_exception_write_refuses_file_the_gate_would_reject() {
    assert_init_exception_refused(EXPIRED_EXCEPTION, "POLICY_EXCEPTION_EXPIRED");
}

#[test]
fn init_exception_write_leaves_only_the_exceptions_file() {
    let tmp = tempdir().expect("tempdir");
    write_profile_file(tmp.path(), CANONICAL_EXCEPTIONS, ACTIVE_EXCEPTION);

    let out = init_exception_write(tmp.path());

    assert_eq!(out.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(profile_dir_entries(tmp.path()), vec![String::from("exceptions.toml")]);
    let written = fs::read_to_string(tmp.path().join(CANONICAL_EXCEPTIONS)).expect("canonical");
    assert!(written.starts_with(ACTIVE_EXCEPTION), "written: {written}");
    assert!(written.contains("review = \"PR-42\""), "written: {written}");
}

#[test]
fn prune_exceptions_write_leaves_only_the_exceptions_file() {
    let tmp = tempdir().expect("tempdir");
    let content = format!("{ACTIVE_EXCEPTION}{EXPIRED_EXCEPTION}");
    write_profile_file(tmp.path(), CANONICAL_EXCEPTIONS, &content);

    let out = titania_bin()
        .current_dir(tmp.path())
        .args(["prune-exceptions", "--write"])
        .output()
        .expect("run prune-exceptions");

    assert_eq!(out.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(profile_dir_entries(tmp.path()), vec![String::from("exceptions.toml")]);
}
