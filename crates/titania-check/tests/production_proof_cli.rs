#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

use serde_json::Value;
use std::{
    env, fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Command, Output},
};
use tempfile::TempDir;

const FIXED: &[&str] = &[
    ".titania/production-proof.lock",
    "contracts/proof_obligations.yaml",
    ".moon/tasks/all.yml",
    ".titania/profiles/strict-ai/policy.toml",
    ".titania/profiles/strict-ai/exceptions.toml",
    "Cargo.toml",
    "Cargo.lock",
    ".cargo/config.toml",
    "rust-toolchain.toml",
    "crates/titania-core/Cargo.toml",
    "crates/titania-core/src/lib.rs",
    "crates/titania-core/src/receipt.rs",
    "crates/titania-core/src/receipt/schema.rs",
    "crates/titania-core/src/receipt/serde_support.rs",
];

const TOOL_PAYLOADS: &[&str] = &[
    "verus",
    "rust_verify",
    "z3",
    "verus-root",
    "version.json",
    "libverus_builtin.rlib",
    "libverus_builtin_macros.so",
    "libverus_state_machines_macros.so",
    "libvstd.rlib",
    "vstd.vir",
];

const LOCK_PATH: &str = ".titania/production-proof.lock";
const REGISTRY_PATH: &str = "contracts/proof_obligations.yaml";
const RECEIPT: &str = "verification/verus/receipt_schema.rs";
const STALE_VERDICT: &str = "{\"verdict\":\"pass\",\"verified\":1}\n";
const WRONG_PAYLOAD: &[u8] = b"not the pinned payload\n";

struct Fixture {
    workspace: TempDir,
    tools: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let source = source_checkout();
        let workspace = tempfile::tempdir().expect("private workspace must be created");
        for name in FIXED {
            copy_into(&source, workspace.path(), name);
        }
        for entry in fs::read_dir(source.join("verification/verus"))
            .expect("proof source root must be listed")
        {
            let name = entry
                .expect("proof source entry must be readable")
                .file_name()
                .into_string()
                .expect("proof file name must be UTF-8");
            let lower = name.to_ascii_lowercase();
            if lower.ends_with(".rs") || lower.ends_with(".vr") {
                copy_into(&source, workspace.path(), &format!("verification/verus/{name}"));
            }
        }
        let tools = tempfile::tempdir().expect("tool fixture must be created");
        let root = tools.path().join("verus-root");
        fs::create_dir(&root).expect("tool root must be created");
        for name in TOOL_PAYLOADS {
            fs::write(root.join(name), WRONG_PAYLOAD).expect("tool payload must be written");
        }
        Self { workspace, tools }
    }

    fn root(&self) -> &Path {
        self.workspace.path()
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root().join(name)
    }

    fn tool_root(&self) -> PathBuf {
        self.tools.path().join("verus-root")
    }

    fn write(&self, name: &str, bytes: impl AsRef<[u8]>) {
        let path = self.path(name);
        fs::create_dir_all(path.parent().expect("fixture path has a parent"))
            .expect("fixture parent must exist");
        fs::write(path, bytes).expect("fixture file must be written");
    }

    fn append(&self, name: &str, suffix: &str) {
        let mut bytes = fs::read(self.path(name)).expect("fixture file must be readable");
        bytes.extend_from_slice(suffix.as_bytes());
        fs::write(self.path(name), bytes).expect("fixture file must be rewritten");
    }

    fn replace(&self, name: &str, from: &str, to: &str) {
        let text = fs::read_to_string(self.path(name)).expect("fixture file must be readable");
        assert!(text.contains(from), "fixture file must contain the declaration to redirect");
        fs::write(self.path(name), text.replacen(from, to, 1))
            .expect("fixture file must be rewritten");
    }

    fn remove(&self, name: &str) {
        fs::remove_file(self.path(name)).expect("fixture file must be removed");
    }

    fn run(&self) -> Output {
        invoke(self.root(), Some(&self.tool_root()))
    }
}

fn source_checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn copy_into(source: &Path, dest: &Path, name: &str) {
    let target = dest.join(name);
    fs::create_dir_all(target.parent().expect("fixed path has a parent"))
        .expect("fixture directory must be created");
    let _bytes_copied = fs::copy(source.join(name), &target)
        .unwrap_or_else(|error| panic!("cannot copy {name}: {error}"));
}

fn invoke(dir: &Path, tool_root: Option<&Path>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_titania-check"));
    let _configured = command.arg("verify-production-proofs").current_dir(dir).env_clear();
    if let Some(root) = tool_root {
        let _configured = command.env("TITANIA_VERUS_ROOT", root);
    }
    command.output().expect("titania-check must start")
}

fn registry(extra: &str) -> String {
    format!("version: 1\ntargets:\n  - path: {RECEIPT}\n    authority: production\n{extra}")
}

fn entry(path: &str) -> String {
    format!("  - path: {path}\n    authority: production\n")
}

fn assert_denied(output: &Output, fragment: &str) {
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.status.code(), Some(1), "denial must exit 1; output: {text}");
    assert!(text.contains("Production proof denied: "), "denial must be reported; output: {text}");
    assert!(text.contains(fragment), "expected `{fragment}` in output: {text}");
    assert!(!text.contains("Production proof passed"), "denial must never accept; output: {text}");
}

fn attempts(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(root.join(".titania/out/production-proof")) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .map(|entry| entry.expect("attempt entry must be readable").path())
        .filter(|path| !path.ends_with("attempt-stale"))
        .collect();
    paths.sort();
    paths
}

fn assert_durable_denial(root: &Path, fragment: &str) {
    let fresh = attempts(root);
    assert_eq!(fresh.len(), 1, "exactly one fresh attempt must be durable");
    let bytes = fs::read(fresh[0].join("verdict.json")).expect("denial verdict must be durable");
    let verdict: Value = serde_json::from_slice(&bytes).expect("denial verdict must be JSON");
    assert_eq!(verdict["verdict"], "deny");
    let reason = verdict["reason"].as_str().expect("denial reason must be text");
    assert!(reason.contains(fragment), "expected `{fragment}` in durable reason: {reason}");
}

fn assert_recorded_denial(fixture: &Fixture, fragment: &str) {
    let output = fixture.run();
    assert_denied(&output, fragment);
    assert_durable_denial(fixture.root(), fragment);
}

#[test]
fn registry_missing_denies_durably() {
    let fixture = Fixture::new();
    fixture.remove(REGISTRY_PATH);
    assert_recorded_denial(&fixture, "cannot open confined path contracts/proof_obligations.yaml");
}

#[test]
fn registry_empty_denies_durably() {
    let fixture = Fixture::new();
    fixture.write(REGISTRY_PATH, "");
    assert_recorded_denial(&fixture, "registry is missing a `version:` line");
}

#[test]
fn registry_malformed_denies_durably() {
    let fixture = Fixture::new();
    fixture.write(REGISTRY_PATH, "version: 1\ntargets:\n  bogus\n");
    assert_recorded_denial(&fixture, "registry has an unexpected line 3");
}

#[test]
fn registry_non_utf8_denies_durably() {
    let fixture = Fixture::new();
    fixture.write(REGISTRY_PATH, [0xff_u8, 0xfe]);
    assert_recorded_denial(&fixture, "invalid utf-8");
}

#[test]
fn registry_unsupported_version_denies_durably() {
    let fixture = Fixture::new();
    fixture.write(
        REGISTRY_PATH,
        format!("version: 2\ntargets:\n  - path: {RECEIPT}\n    authority: production\n"),
    );
    assert_recorded_denial(&fixture, "unsupported proof registry version: 2");
}

#[test]
fn registry_symlink_denies_durably() {
    let fixture = Fixture::new();
    let real = fixture.path("registry-copy.yaml");
    fs::write(&real, registry("")).expect("registry copy must be written");
    fixture.remove(REGISTRY_PATH);
    symlink(&real, fixture.path(REGISTRY_PATH)).expect("registry symlink must be created");
    assert_recorded_denial(&fixture, "cannot open confined path contracts/proof_obligations.yaml");
}

#[test]
fn registry_non_clean_inventory_denies_durably() {
    for extra in
        [entry("verification/verus/absent.rs"), entry("verification/verus/Receipt_schema.rs")]
    {
        let fixture = Fixture::new();
        fixture.write(REGISTRY_PATH, registry(&extra));
        assert_recorded_denial(&fixture, "production proof inventory rejected");
    }
}

#[test]
fn registry_wrong_role_denies_durably() {
    let fixture = Fixture::new();
    fixture.replace(
        REGISTRY_PATH,
        &format!("  - path: {RECEIPT}\n    authority: production"),
        &format!("  - path: {RECEIPT}\n    authority: smoke-fixture"),
    );
    assert_recorded_denial(
        &fixture,
        &format!("required production obligation removed from registry: {RECEIPT}"),
    );
}

#[test]
fn registry_escaping_and_nested_paths_deny_durably() {
    for path in [
        "../escape.rs",
        "/tmp/escape.rs",
        "verification/verus/nested/receipt_schema.rs",
        "verification/verus//receipt_schema.rs",
        "verification/verus/./receipt_schema.rs",
        "verification/verus/../verus/receipt_schema.rs",
        "verification\\verus\\receipt_schema.rs",
    ] {
        let fixture = Fixture::new();
        fixture.write(REGISTRY_PATH, registry(&entry(path)));
        assert_recorded_denial(&fixture, &format!("invalid proof registry path: {path}"));
    }
}

#[test]
fn registry_near_match_paths_deny_durably() {
    for path in [
        "verification/verus/receipt_schema.RS",
        "verification/verus/receipt_schema.rs.bak",
        "verification/verus/receipt_schema.txt",
        "verification/verus/receipt_schema",
        "verification/verus/",
    ] {
        let fixture = Fixture::new();
        fixture.write(REGISTRY_PATH, registry(&entry(path)));
        assert_recorded_denial(&fixture, &format!("invalid proof registry path: {path}"));
    }
}

#[test]
fn proof_candidate_symlink_denies_durably() {
    let fixture = Fixture::new();
    symlink("receipt_schema.rs", fixture.path("verification/verus/linked.rs"))
        .expect("candidate symlink must be created");
    assert_recorded_denial(&fixture, "cannot open confined path linked.rs");
}

#[test]
fn proof_source_ancestor_symlink_denies_durably() {
    let fixture = Fixture::new();
    let real = fixture.tools.path().join("real-verus");
    fs::create_dir(&real).expect("redirect target must be created");
    fs::remove_dir_all(fixture.path("verification/verus"))
        .expect("proof source root must be removed");
    symlink(&real, fixture.path("verification/verus")).expect("ancestor symlink must be created");
    assert_recorded_denial(&fixture, "cannot open confined path verification/verus");
}

#[test]
fn lock_drift_denies_durably() {
    let fixture = Fixture::new();
    fixture.append(LOCK_PATH, "# drift\n");
    assert_recorded_denial(
        &fixture,
        "production proof digest pin mismatch: .titania/production-proof.lock",
    );
}

#[test]
fn module_redirection_denies_durably() {
    let fixture = Fixture::new();
    fixture.replace(
        "crates/titania-core/src/receipt.rs",
        "mod serde_support;",
        "#[path = \"redirected_serde.rs\"]\nmod serde_support;",
    );
    fixture.write(
        "crates/titania-core/src/redirected_serde.rs",
        "pub(super) fn wrong_serde() -> u8 {\n    0\n}\n",
    );
    assert_recorded_denial(
        &fixture,
        "production proof digest pin mismatch: crates/titania-core/src/receipt.rs",
    );
}

#[test]
fn proof_input_drift_denies_durably() {
    let fixture = Fixture::new();
    fixture.append(RECEIPT, "\npub const DRIFT: u8 = 0;\n");
    assert_recorded_denial(&fixture, &format!("production proof digest pin mismatch: {RECEIPT}"));
}

#[test]
fn stale_receipt_does_not_authorize() {
    let fixture = Fixture::new();
    let stale = ".titania/out/production-proof/attempt-stale/verdict.json";
    fixture.write(stale, STALE_VERDICT);
    assert_recorded_denial(&fixture, "digest pin mismatch: libverus_builtin.rlib");
    let kept = fs::read_to_string(fixture.path(stale)).expect("stale receipt must remain readable");
    assert_eq!(kept, STALE_VERDICT, "stale receipt must be left untouched");
}

#[test]
fn tool_payload_drift_denies_durably() {
    let fixture = Fixture::new();
    assert_recorded_denial(&fixture, "production proof digest pin mismatch: libverus_builtin.rlib");
}

#[test]
fn tool_root_unset_denies_durably() {
    let fixture = Fixture::new();
    let output = invoke(fixture.root(), None);
    assert_denied(&output, "configure TITANIA_VERUS_ROOT");
    assert_durable_denial(fixture.root(), "configure TITANIA_VERUS_ROOT");
    let first = attempts(fixture.root());
    let second_output = invoke(fixture.root(), None);
    assert_denied(&second_output, "configure TITANIA_VERUS_ROOT");
    let both = attempts(fixture.root());
    assert_eq!(both.len(), 2, "two attempts must keep separate records");
    assert!(both.contains(&first[0]), "the first attempt must remain available");
    for attempt in both {
        let permissions = fs::metadata(&attempt).expect("attempt directory exists").permissions();
        assert_eq!(permissions.mode() & 0o077, 0, "attempt directory must be private");
        assert!(attempt.join("verdict.json").is_file(), "attempt must have a durable verdict");
    }
}

#[test]
fn tool_root_relative_denies_durably() {
    let fixture = Fixture::new();
    let output = invoke(fixture.root(), Some(Path::new("relative-verus")));
    assert_denied(&output, "expected an absolute path: relative-verus");
    assert_durable_denial(fixture.root(), "expected an absolute path: relative-verus");
}

#[test]
fn tool_payloads_missing_deny_durably() {
    let fixture = Fixture::new();
    let empty = fixture.tools.path().join("empty-verus");
    fs::create_dir(&empty).expect("empty tool root must be created");
    let output = invoke(fixture.root(), Some(&empty));
    assert_denied(&output, "cannot open confined path libverus_builtin.rlib");
    assert_durable_denial(fixture.root(), "cannot open confined path libverus_builtin.rlib");
}

#[test]
fn evidence_out_file_denies_without_record() {
    let fixture = Fixture::new();
    fixture.write(".titania/out", "not a directory");
    let output = fixture.run();
    assert_denied(&output, "cannot open confined path out");
    assert_eq!(
        fs::read_to_string(fixture.path(".titania/out")).expect("blocking file must remain"),
        "not a directory",
    );
    assert!(
        attempts(fixture.root()).is_empty(),
        "no attempt may be recorded without an evidence directory"
    );
}

#[test]
fn evidence_out_symlink_denies_without_redirection() {
    let fixture = Fixture::new();
    let real = fixture.tools.path().join("real-out");
    fs::create_dir(&real).expect("redirect target must be created");
    symlink(&real, fixture.path(".titania/out")).expect("evidence symlink must be created");
    let output = fixture.run();
    assert_denied(&output, "cannot open confined path out");
    assert_eq!(
        fs::read_dir(&real).expect("redirect target must be listed").count(),
        0,
        "evidence must not follow symlink"
    );
}

#[test]
fn evidence_production_proof_file_denies_without_record() {
    let fixture = Fixture::new();
    fixture.write(".titania/out/production-proof", "blocked");
    let output = fixture.run();
    assert_denied(&output, "cannot open confined path production-proof");
    assert!(
        attempts(fixture.root()).is_empty(),
        "no attempt may be recorded through a blocked evidence path"
    );
}

#[test]
fn shared_writable_checkout_parent_denies_before_recording() {
    let shared = tempfile::tempdir().expect("shared parent must be created");
    fs::set_permissions(shared.path(), fs::Permissions::from_mode(0o777))
        .expect("shared parent must be writable");
    let root = tempfile::tempdir_in(shared.path()).expect("private checkout must be created");

    let output = invoke(root.path(), None);

    assert_denied(
        &output,
        &format!("evidence directory is writable by a different user: {}", shared.path().display()),
    );
    assert!(!root.path().join(".titania").exists());
}

fn seed_release_lanes(fixture: &Fixture) {
    for (file, lane) in [
        ("fmt", "Fmt"),
        ("compile", "Compile"),
        ("clippy", "Clippy"),
        ("ast-grep", "AstGrep"),
        ("dylint", "Dylint"),
        ("panic-scan", "PanicScan"),
        ("policy-scan", "PolicyScan"),
        ("test", "Test"),
        ("deny", "Deny"),
        ("build", "Build"),
    ] {
        let artifact = serde_json::json!({
            "lane": lane,
            "outcome": {"Clean": {"evidence": {
                "command": {"executable": "titania-check", "argv": ["titania-check", "run-lane", file]},
                "tool_version": "fixture",
                "exit_status": {"Exited": {"code": 0}},
                "parsed_result_digest": "0".repeat(64),
            }}},
        });
        fixture.write(&format!(".titania/out/release/{file}.json"), artifact.to_string());
    }
}

fn run_release_task(fixture: &Fixture) -> Output {
    for file in [".moon/workspace.yml", ".moon/project.yml"] {
        copy_into(&source_checkout(), fixture.root(), file);
    }
    let launcher = fixture.path("bin/cargo");
    fixture.write(
        "bin/cargo",
        r#"#!/bin/sh
set -eu
[ "$1 $2 $3 $4 $5 $6" = 'run --frozen --quiet -p titania-check --' ]
shift 6
case "$*" in
  'aggregate --scope release'|verify-production-proofs) exec "$TITANIA_TEST_CLI" "$@" ;;
  *) exit 97 ;;
esac
"#,
    );
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o700))
        .expect("fixture cargo launcher must be executable");
    let inherited_path = env::var_os("PATH").expect("Moon must be on PATH");
    let path = env::join_paths(
        std::iter::once(fixture.path("bin")).chain(env::split_paths(&inherited_path)),
    )
    .expect("fixture search path must be valid");
    let mut moon = Command::new("moon");
    for (name, _) in env::vars_os().filter(|(name, _)| name.to_string_lossy().starts_with("MOON_"))
    {
        let _removed = moon.env_remove(name);
    }
    moon.args(["run", "--no-actions", "--upstream", "none", ":gate-release"])
        .current_dir(fixture.root())
        .env("PATH", path)
        .env("TITANIA_TEST_CLI", env!("CARGO_BIN_EXE_titania-check"))
        .output()
        .expect("Moon must execute the production release task")
}

#[test]
fn moon_gate_release_denies_after_passing_aggregation() {
    let fixture = Fixture::new();
    fixture.replace(REGISTRY_PATH, "version: 1", "version: 2");
    seed_release_lanes(&fixture);

    let output = run_release_task(&fixture);

    let report = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.find('{').and_then(|start| line.get(start..)))
        .find_map(|message| serde_json::from_str::<Value>(message).ok())
        .unwrap_or_else(|| {
            panic!("release aggregation must emit a JSON report; Moon output: {output:?}")
        });
    assert_eq!(report["variant"], "Pass");
    assert_eq!(report["receipt"]["scope"], "Release");
    assert_eq!(report["per_lane"].as_array().expect("lane records must be a list").len(), 10);
    let reason = "unsupported proof registry version: 2";
    assert_denied(&output, reason);
    assert_durable_denial(fixture.root(), reason);
}
