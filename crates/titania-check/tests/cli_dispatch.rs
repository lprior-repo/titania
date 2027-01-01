use serde_json::Value;
use std::{
    env, fs,
    path::Path,
    process::{Command, Stdio},
};
use tempfile::TempDir;

const EXPECTED_HELP: &str = "\
titania-check — Titania quality gate CLI

USAGE:
    titania-check [OPTIONS]                 Run scoped quality lanes via Moon (default: check).
    titania-check check [OPTIONS]           Run scoped quality lanes via Moon.
    titania-check run-lane <lane-name>      Run a single lane and write findings artifact.
    titania-check aggregate --scope <s> [OPTIONS]
                                            Read existing lane artifacts and emit a report.
    titania-check judge --base <commit> [--head <rev>] [--approve <rule>:<path>]... [OPTIONS]
                                            Check a commit in a private copy against a trusted
                                            commit. Trusts no file the change could have written.
                                            Default scope: release.
    titania-check doctor [OPTIONS]          Report required tools and versions for a scope.
    titania-check explain <rule-id>         Print rule description and metadata.
    titania-check tiger --staged | FILE.rs...   Check staged changes or strict files locally.
    titania-check setup-hermetic            Create hermetic CARGO_HOME / RUSTUP_HOME symlinks.
    titania-check verify-production-proofs  Require fresh production proof for Titania.

RULES AND POLICY:
    titania-check list-rules [OPTIONS]      List catalog rules (--prefix <id>, --source <tool>).
    titania-check policy-audit [OPTIONS]    Print the policy digest and expiring exceptions
                                            (--warn-days <n>, default 14).
    titania-check init-exception --rule <id> --path <file> --owner <who> --reason <why>
                                 --review <ref> [--days <n>] [--write]
                                            Print a validated [[exceptions]] entry expiring in
                                            --days (default 30); --write appends it to the
                                            exceptions file.
    titania-check prune-exceptions [--write] [OPTIONS]
                                            List expired entries in
                                            .titania/profiles/strict-ai/exceptions.toml;
                                            --write removes them from that file.

REPORTS:
    titania-check diff <base.json> <curr.json> [--fail-on-regression] [OPTIONS]
                                            Compare two reports; --fail-on-regression exits 1
                                            on added findings or gate failures.
    titania-check stats <report.json> [OPTIONS]
                                            Count findings by rule, lane, and file.
    titania-check filter <report.json> [OPTIONS]
                                            Keep findings matching --rule <prefix>, --lane,
                                            --file <prefix>, and --effect.
    titania-check merge <report.json>... [OPTIONS]
                                            Merge reports: worst variant wins, findings are
                                            de-duplicated.
    titania-check trend <report.json>... [OPTIONS]
                                            Track finding counts across an ordered series.
    titania-check baseline create <report.json> [--out <path>]
                                            Write a digest-sealed baseline of the findings.
    titania-check baseline check <baseline.json> <report.json> [--fail-on-new] [OPTIONS]
                                            Emit only findings absent from the baseline;
                                            --fail-on-new exits 1 when any remain.
    titania-check baseline ratchet <baseline.json> <report.json> [--out <path>]
                                            Drop baseline entries the report no longer has.
    titania-check verify-receipt <report.json> [OPTIONS]
                                            Check a Pass receipt: digests, clean lanes, and
                                            the scope's lane set; --expect-policy-digest,
                                            --expect-source-digest, --expect-toolchain-digest
                                            pin digests (exit 1 when invalid).

OPTIONS:
    --scope <edit|prepush|release>          Gate scope (default: edit).
    --emit <format>                         Output format. Report formats: json, sarif, github,
                                            junit, markdown, codeclimate, checkstyle, csv, html
                                            for check, aggregate (default json), filter, merge,
                                            baseline check (default json).
                                            json|human: doctor, list-rules, policy-audit, stats,
                                            prune-exceptions, verify-receipt (default human).
                                            json|human|markdown: diff, trend (default human).
    --out <path>                            Write output to a file instead of stdout.
    --version, -V                           Print version and git SHA, then exit 0.

FILES:
    .titania/profiles/strict-ai/policy.toml      strict-ai policy profile (v1-spec §9.7).
    .titania/profiles/strict-ai/exceptions.toml  Policy exceptions file (v1-spec §9.8).
    .titania/out/<scope>/<lane>.json             Lane artifacts read by aggregate.

LANES (run-lane):
    fmt, compile, clippy, ast-grep, dylint, panic-scan, policy-scan,
    test, deny, build, kani, mutants

EXIT CODES:
    0  Pass
    1  Reject (code findings and/or gate failures)
    2  PolicyError
    3  InputError
    >=4 Internal error

See `titania-check explain <rule-id>` for rule details and v1-spec.md for the
full specification.\n";

fn binary() -> std::path::PathBuf {
    env::var("CARGO_BIN_EXE_titania-check")
        .expect("CARGO_BIN_EXE_titania-check not set — run via `cargo test`")
        .into()
}

fn run(args: &[&str]) -> (i32, String, String) {
    let cwd = env::current_dir().expect("test current directory must be available");
    run_in(&cwd, args)
}

fn assert_exact_help(args: &[&str]) {
    let workspace = tempfile::tempdir().expect("tempdir must be created");
    let (code, stdout, stderr) = run_in(workspace.path(), args);
    assert_eq!(code, 0, "help request must exit 0, got {code}; stderr: {stderr}");
    assert_eq!(stdout, EXPECTED_HELP, "help output must match the pinned contract");
    assert!(stderr.is_empty(), "help request must not write stderr, got: {stderr}");
}

fn run_in(cwd: &Path, args: &[&str]) -> (i32, String, String) {
    static CLIPPY_FIXTURE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _slot = if args == ["run-lane", "clippy"] {
        match CLIPPY_FIXTURE.lock() {
            Ok(guard) => Some(guard),
            Err(error) => return (-1, String::new(), error.to_string()),
        }
    } else {
        None
    };
    let mut cmd = Command::new(binary());
    let _ = cmd.current_dir(cwd);
    let _ = cmd.args(args);
    let _ = cmd.stdout(Stdio::piped());
    let _ = cmd.stderr(Stdio::piped());

    #[cfg(unix)]
    let _ = cmd.env("TITANIA_MOON_BIN", "/bin/true");

    if let Ok(ctd) = env::var("CARGO_TARGET_DIR") {
        let _ = cmd.env("CARGO_TARGET_DIR", ctd);
    }

    let output = match cmd.output() {
        Ok(output) => output,
        Err(error) => return (-1, String::new(), error.to_string()),
    };
    let Some(code) = output.status.code() else {
        return (-1, String::new(), output.status.to_string());
    };
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    (code, stdout, stderr)
}

fn run_in_without_policy_env(cwd: &Path, args: &[&str]) -> (i32, String, String) {
    let mut cmd = Command::new(binary());
    let _ = cmd.current_dir(cwd);
    let _ = cmd.args(args);
    let _ = cmd.stdout(Stdio::piped());
    let _ = cmd.env_remove("RUSTFLAGS");
    let _ = cmd.env_remove("CARGO_ENCODED_RUSTFLAGS");
    let _ = cmd.env_remove("RUSTC_WRAPPER");
    let _ = cmd.env_remove("RUSTC_WORKSPACE_WRAPPER");
    let _ = cmd.env_remove("RUSTC_BOOTSTRAP");
    #[cfg(unix)]
    let _ = cmd.env("TITANIA_MOON_BIN", "/bin/true");

    if let Ok(ctd) = env::var("CARGO_TARGET_DIR") {
        let _ = cmd.env("CARGO_TARGET_DIR", ctd);
    }
    let _ = cmd.env("CARGO_HOME", cwd.join(".titania").join("hermetic").join("cargo-home"));
    let _ = cmd.env("RUSTUP_HOME", cwd.join(".titania").join("hermetic").join("rustup-home"));

    let output = cmd.output().expect("failed to spawn titania-check");
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    (code, stdout, stderr)
}

fn assert_stderr_contains(stderr: &str, needle: &str) {
    assert!(stderr.contains(needle), "stderr should contain {needle:?}, got: {stderr}");
}

fn assert_input_error(code: i32, stdout: &str, stderr: &str) {
    assert_eq!(code, 3, "exit code should be InputError(3), stderr: {stderr}");
    assert!(stdout.is_empty(), "InputError paths must not write stdout, got: {stdout}");
    assert_stderr_contains(stderr, "InputError:");
}

fn assert_known_explain(args: &[&str], rule: &str) {
    let (code, stdout, stderr) = run(args);
    assert_eq!(code, 0, "known explain rule must exit 0, stderr: {stderr}");
    assert!(stderr.is_empty(), "known explain rule must not write stderr: {stderr}");
    assert!(stdout.starts_with(rule), "stdout must start with {rule}: {stdout}");
    assert!(stdout.contains("Pattern:"), "stdout must include pattern metadata: {stdout}");
    assert!(stdout.contains("Effect:"), "stdout must include effect metadata: {stdout}");
    assert!(
        stdout.contains("Example violation:"),
        "stdout must include violation sample: {stdout}"
    );
    assert!(stdout.contains("Example repair:"), "stdout must include repair sample: {stdout}");
}

fn assert_empty_workspace_reject(args: &[&str], expected_gate_failures: usize) {
    let workspace = tempfile::tempdir().expect("tempdir must be created");
    let (code, stdout, stderr) = run_in(workspace.path(), args);
    assert_eq!(code, 1, "reject reports must exit 1, stderr: {stderr}");
    assert!(stderr.is_empty(), "aggregate success path must not write stderr: {stderr}");
    let report: serde_json::Value = serde_json::from_str(&stdout).expect("stdout must be JSON");
    assert_eq!(report["variant"], "Reject");
    assert_eq!(
        report["gate_failures"].as_array().map(|items| items.len()),
        Some(expected_gate_failures),
    );
    assert_eq!(report["code_findings"].as_array().map(|items| items.len()), Some(0));
    assert_eq!(
        report["per_lane"].as_array().map(|items| items.len()),
        Some(expected_gate_failures),
    );
}

fn package(name: &str, lib_rs: &str, main_rs: &str) -> Result<TempDir, std::io::Error> {
    #[cfg(target_os = "linux")]
    let temp = tempfile::tempdir_in("/var/tmp")?;
    #[cfg(not(target_os = "linux"))]
    let temp = tempfile::tempdir()?;
    fs::write(
        temp.path().join("rust-toolchain.toml"),
        include_str!("../../../rust-toolchain.toml"),
    )?;
    fs::write(
        temp.path().join("Cargo.toml"),
        format!(
            "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\
             description = \"temporary Titania lane test package\"\n\
             license = \"MIT\"\n\
             repository = \"https://example.com/titania-test\"\n\
             readme = \"README.md\"\n\
             keywords = [\"titania\"]\n\
             categories = [\"development-tools\"]\n"
        ),
    )?;
    fs::create_dir_all(temp.path().join("src"))?;
    fs::write(temp.path().join("src/lib.rs"), lib_rs)?;
    fs::write(temp.path().join("README.md"), "# Temporary Titania lane fixture\n")?;
    fs::write(temp.path().join("src/main.rs"), main_rs)?;
    Ok(temp)
}

fn fmt_artifact_path(root: &Path) -> std::path::PathBuf {
    root.join(".titania/out/edit/fmt.json")
}

fn clippy_artifact_path(root: &Path) -> std::path::PathBuf {
    root.join(".titania/out/edit/clippy.json")
}

fn prepush_test_artifact_path(root: &Path) -> std::path::PathBuf {
    root.join(".titania/out/prepush/test.json")
}

fn release_policy_artifact_path(root: &Path) -> std::path::PathBuf {
    root.join(".titania/out/release/policy-scan.json")
}

fn generate_lockfile(root: &Path) {
    let output = Command::new("cargo")
        .current_dir(root)
        .arg("generate-lockfile")
        .output()
        .expect("cargo generate-lockfile must run");
    assert!(
        output.status.success(),
        "cargo generate-lockfile must succeed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(unix)]
#[test]
fn cli_args_default_scope_edit() {
    assert_empty_workspace_reject(&["--emit", "json"], 7);
}

#[cfg(unix)]
#[test]
fn cli_args_scope_prepush() {
    assert_empty_workspace_reject(&["--emit", "json", "--scope", "prepush"], 9);
}

#[cfg(unix)]
#[test]
fn cli_args_scope_release() {
    assert_empty_workspace_reject(&["--emit", "json", "--scope", "release"], 10);
}

#[cfg(unix)]
#[test]
fn cli_args_emit_json_flag() {
    assert_empty_workspace_reject(&["--emit", "json"], 7);
}

#[cfg(unix)]
#[test]
fn cli_args_out_path() {
    let workspace = tempfile::tempdir().expect("tempdir must be created");
    let out_path = workspace.path().join("report.json");
    let (code, stdout, _stderr) =
        run_in(workspace.path(), &["--emit", "json", "--out", out_path.to_str().unwrap()]);
    assert_eq!(code, 1, "reject must exit 1");
    assert!(stdout.is_empty(), "--out must suppress stdout");
    let report_text =
        fs::read_to_string(&out_path).expect("--out path must contain the report file");
    let report: serde_json::Value =
        serde_json::from_str(&report_text).expect("written report must be valid JSON");
    assert_eq!(report["variant"], "Reject");
    assert_eq!(report["gate_failures"].as_array().map(|items| items.len()), Some(7),);
}
#[test]
fn cli_args_unknown_scope_rejected() {
    let (code, stdout, stderr) = run(&["--scope", "definitely-unknown-scope"]);
    assert_input_error(code, &stdout, &stderr);
    assert_eq!(
        stderr,
        "InputError: unknown scope 'definitely-unknown-scope'; expected one of: edit, prepush, release\n"
    );
}

#[test]
fn aggregate_missing_scope_lists_accepted_spellings() {
    let (code, stdout, stderr) = run(&["aggregate"]);
    assert_input_error(code, &stdout, &stderr);
    assert_eq!(stderr, "InputError: aggregate requires --scope <edit|prepush|release>\n");
}

#[cfg(unix)]
#[test]
fn dispatch_default_check_aggregates_empty_workspace() {
    assert_empty_workspace_reject(&["--emit", "json"], 7);
}

#[test]
fn dispatch_run_lane_fmt_writes_typed_clean_artifact() {
    let temp =
        package("dispatch_fmt_clean", "pub fn value() -> u8 {\n    1\n}\n", "fn main() {}\n")
            .expect("temp package must be created");
    let (code, stdout, stderr) = run_in(temp.path(), &["run-lane", "fmt"]);
    assert_eq!(code, 0, "run-lane fmt on clean project must exit 0, stderr: {stderr}");
    assert!(stdout.is_empty(), "run-lane fmt must not write stdout, got: {stdout}");
    assert!(stderr.is_empty(), "run-lane fmt must not write stderr, got: {stderr}");
    let artifact = fmt_artifact_path(temp.path());
    assert!(artifact.exists(), "fmt artifact must exist at .titania/out/edit/fmt.json");
    let payload = fs::read_to_string(&artifact).expect("must read fmt artifact");
    let json: Value = serde_json::from_str(&payload).expect("artifact must be valid JSON");
    assert_eq!(json["lane"].as_str(), Some("Fmt"), "lane must be Fmt");
    assert!(json["outcome"].get("Clean").is_some(), "outcome must be Clean");
    let evidence = &json["outcome"]["Clean"]["evidence"];
    let cmd = &evidence["command"];
    assert_eq!(cmd["executable"].as_str(), Some("cargo"), "command executable must be cargo");
    let argv: Vec<&str> = cmd["argv"]
        .as_array()
        .expect("argv must be a JSON array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert_eq!(
        argv,
        vec!["cargo", "fmt", "--all", "--check"],
        "command argv must be [cargo, fmt, --all, --check]; got {argv:?}"
    );
    assert!(
        evidence["tool_version"].as_str().is_some(),
        "tool_version must be non-null, got: {:#}",
        evidence["tool_version"]
    );
    assert_eq!(
        evidence["exit_status"]["Exited"]["code"].as_i64(),
        Some(0),
        "exit_status.Exited.code must be 0, got: {:#}",
        evidence["exit_status"]
    );
}

#[test]
fn dispatch_run_lane_clippy_executes_on_clean_project() {
    let temp = package(
        "dispatch_clippy_clean",
        "#[must_use]\npub const fn value() -> u8 {\n    1\n}\n",
        "fn main() {}\n",
    )
    .expect("temp package must be created");
    generate_lockfile(temp.path());
    let (code, stdout, stderr) = run_in(temp.path(), &["run-lane", "clippy"]);
    assert_eq!(code, 0, "run-lane clippy on clean project must exit 0, stderr: {stderr}");
    assert!(stdout.is_empty(), "run-lane clippy must not write stdout, got: {stdout}");
    assert!(stderr.is_empty(), "run-lane clippy must not write stderr, got: {stderr}");
    let artifact = clippy_artifact_path(temp.path());
    assert!(artifact.exists(), "clippy artifact must exist at .titania/out/edit/clippy.json");
    let payload = fs::read_to_string(&artifact).expect("must read clippy artifact");
    let json: Value = serde_json::from_str(&payload).expect("artifact must be valid JSON");
    assert_eq!(json["lane"].as_str(), Some("Clippy"), "lane must be Clippy");
    assert!(json["outcome"].get("Clean").is_some(), "outcome must be Clean");
}

#[test]
fn dispatch_run_lane_test_successful_cargo_output_writes_clean_artifact() {
    let lib_rs = r#"
pub fn value() -> u8 {
    1
}

#[cfg(test)]
mod tests {
    use super::value;

    #[test]
    fn value_is_one() {
        assert_eq!(value(), 1);
    }
}
"#;
    let temp = package("dispatch_test_clean_output", lib_rs, "fn main() {}\n")
        .expect("temp package must be created");
    generate_lockfile(temp.path());

    let (code, stdout, stderr) = run_in(temp.path(), &["run-lane", "test"]);

    assert_eq!(code, 0, "run-lane test on clean project must exit 0, stderr: {stderr}");
    assert!(stdout.is_empty(), "run-lane test must not write stdout, got: {stdout}");
    assert!(stderr.is_empty(), "clean run-lane test must not write stderr, got: {stderr}");

    let artifact = prepush_test_artifact_path(temp.path());
    assert!(artifact.exists(), "test artifact must exist at .titania/out/prepush/test.json");
    let payload = fs::read_to_string(&artifact).expect("must read test artifact");
    let json: Value = serde_json::from_str(&payload).expect("artifact must be valid JSON");

    assert_eq!(json["lane"].as_str(), Some("Test"), "lane must be Test");
    assert!(json["outcome"].get("Clean").is_some(), "successful cargo test output must be Clean");
    assert!(
        json["outcome"].get("Findings").is_none(),
        "successful cargo test output must not produce Findings: {:#}",
        json["outcome"]
    );
}

#[test]
fn dispatch_run_lane_test_nonzero_cargo_output_writes_tool_failure_artifact() {
    let lib_rs = r#"
#[cfg(test)]
mod tests {
    #[test]
    fn value_is_not_two() {
        assert_eq!(1, 2);
    }
}
"#;
    let temp = package("dispatch_test_nonzero_output", lib_rs, "fn main() {}\n")
        .expect("temp package must be created");
    generate_lockfile(temp.path());

    let (code, stdout, stderr) = run_in(temp.path(), &["run-lane", "test"]);

    assert_eq!(code, 1, "run-lane test with failing cargo test must reject, stderr: {stderr}");
    assert!(stdout.is_empty(), "run-lane test must not write stdout, got: {stdout}");

    let artifact = prepush_test_artifact_path(temp.path());
    assert!(artifact.exists(), "test artifact must exist at .titania/out/prepush/test.json");
    let payload = fs::read_to_string(&artifact).expect("must read test artifact");
    let json: Value = serde_json::from_str(&payload).expect("artifact must be valid JSON");

    assert_eq!(json["lane"].as_str(), Some("Test"), "lane must be Test");
    assert!(json["outcome"].get("Clean").is_none(), "nonzero cargo test must not be Clean");
    assert!(
        json["outcome"].get("Findings").is_none(),
        "nonzero cargo test must not produce Findings per v1-spec §5"
    );
    let failed = &json["outcome"]["Failed"];
    assert!(failed.get("ToolFailure").is_some(), "must be ToolFailure, got: {failed:#}");
    let tool = failed["ToolFailure"]["tool"].as_str().expect("tool must be a string");
    assert_eq!(tool, "cargo-test", "tool must be cargo-test per v1-spec §11.2");
    let exit_code = failed["ToolFailure"]["termination"]["Exited"]["code"]
        .as_u64()
        .expect("termination must be Exited with code");
    assert_eq!(exit_code, 101, "cargo test exit code must be 101 (test failure)");
}

#[test]
fn dispatch_run_lane_policy_scan_expired_exception_writes_release_findings() {
    let temp =
        package("dispatch_policy_expired_exception", "pub fn value() -> u8 {\n    1\n}\n", "")
            .expect("temp package must be created");
    let exceptions_dir = temp.path().join(".titania/profiles/strict-ai");
    fs::create_dir_all(&exceptions_dir).expect("exceptions directory must be created");
    fs::write(
        exceptions_dir.join("exceptions.toml"),
        r#"
[[exceptions]]
rule_id = "BYPASS_EXPECT_ATTR"
path = "crates/titania-dylint/src/lib.rs"
owner = "titania-maintainers"
reason = "Dylint ABI exports require audited temporary exception"
expires_on = "2020-01-01"
review = "tn-dylint-abi-expect"
"#,
    )
    .expect("expired exceptions fixture must be written");

    let (code, stdout, stderr) =
        run_in_without_policy_env(temp.path(), &["run-lane", "policy-scan"]);

    assert_eq!(code, 1, "expired exception must reject policy-scan, stderr: {stderr}");
    assert!(stdout.is_empty(), "run-lane policy-scan must not write stdout, got: {stdout}");
    assert_stderr_contains(&stderr, "1 finding(s)");

    let artifact = release_policy_artifact_path(temp.path());
    assert!(artifact.exists(), "policy-scan release artifact must exist");
    let payload = fs::read_to_string(&artifact).expect("must read policy-scan release artifact");
    let json: Value = serde_json::from_str(&payload).expect("artifact must be valid JSON");
    assert_eq!(json["lane"].as_str(), Some("PolicyScan"), "lane must be PolicyScan");
    let findings = json["outcome"]["Findings"].as_array().expect("findings must be an array");
    assert_eq!(findings.len(), 1, "expired exception must emit exactly one finding");
    assert_eq!(findings[0]["rule_id"].as_str(), Some("POLICY_EXCEPTION_EXPIRED"));
    assert_eq!(findings[0]["lane"].as_str(), Some("PolicyScan"));
    assert_eq!(findings[0]["effect"].as_str(), Some("Reject"));
    assert!(
        findings[0]["message"]
            .as_str()
            .is_some_and(|message| message.contains("BYPASS_EXPECT_ATTR")),
        "finding must name expired rule, got: {:#}",
        findings[0]["message"]
    );
}

#[test]
fn dispatch_aggregate_subcommand_reads_empty_workspace() {
    assert_empty_workspace_reject(&["aggregate", "--emit", "json", "--scope", "edit"], 7);
}

#[test]
fn dispatch_doctor_emits_human_table() {
    let (code, stdout, stderr) = run(&["doctor", "--scope", "edit"]);
    assert!(stderr.is_empty(), "doctor must not write stderr: {stderr}");
    assert!(stdout.contains("titania-check doctor"), "stdout must contain header: {stdout}");
    assert!(stdout.contains("Tool"), "stdout must contain Tool column header: {stdout}");
    assert!(stdout.contains("Required"), "stdout must contain Required column header: {stdout}");
    assert!(stdout.contains("Status:"), "stdout must contain Status line: {stdout}");
    assert!(code == 0 || code == 3, "doctor exit code must be 0 or 3, got: {code}");
}

#[test]
fn dispatch_explain_known_rule() {
    assert_known_explain(&["explain", "CLIPPY_UNWRAP_USED"], "CLIPPY_UNWRAP_USED");
}

#[test]
fn dispatch_unknown_lane_lists_accepted_spellings() {
    let (code, stdout, stderr) = run(&["run-lane", "nonexistent-lane"]);
    assert_input_error(code, &stdout, &stderr);
    assert_eq!(
        stderr,
        "InputError: unknown lane 'nonexistent-lane'; expected one of: fmt, compile, clippy, ast-grep, dylint, panic-scan, policy-scan, test, deny, build, kani, mutants\n"
    );
}

#[cfg(unix)]
#[test]
fn exit_codes_reject_report_exits_1() {
    assert_empty_workspace_reject(&["--emit", "json"], 7);
}

#[test]
fn exit_codes_unknown_subcommand_rejected() {
    let (code, stdout, stderr) = run(&["badopt"]);
    assert_input_error(code, &stdout, &stderr);
    assert_stderr_contains(&stderr, "unknown subcommand 'badopt'");
}

#[test]
fn exit_codes_clippy_explain_rule() {
    assert_known_explain(&["explain", "CLIPPY_UNWRAP_USED"], "CLIPPY_UNWRAP_USED");
}
#[test]
fn exit_codes_doctor_emits_json() {
    let (code, stdout, stderr) = run(&["doctor", "--scope", "edit", "--emit", "json"]);
    assert!(stderr.is_empty(), "doctor must not write stderr: {stderr}");
    let parsed: serde_json::Value =
        serde_json::from_str(&stdout).expect("stdout must be valid JSON");
    assert_eq!(parsed["scope"], "edit", "JSON must contain scope 'edit'");
    assert!(parsed["tools"].is_array(), "JSON must contain tools array");
    assert!(parsed["status"].is_string(), "JSON must contain status string");
    assert!(
        parsed["status"] == "OK" || parsed["status"] == "MissingRequiredTools",
        "status must be OK or MissingRequiredTools"
    );
    assert!(code == 0 || code == 3, "doctor exit code must be 0 or 3, got: {code}");
}
#[test]
fn exit_codes_run_lane_invalid_lane() {
    let (code, stdout, stderr) = run(&["run-lane", "invalid-lane"]);
    assert_input_error(code, &stdout, &stderr);
    assert_stderr_contains(&stderr, "unknown lane 'invalid-lane'");
}

#[cfg(unix)]
#[test]
fn exit_codes_scope_emit_out_combination() {
    let workspace = tempfile::tempdir().expect("tempdir must be created");
    let out_path = workspace.path().join("test-report.json");
    let (code, stdout, _stderr) = run_in(
        workspace.path(),
        &["--scope", "prepush", "--emit", "json", "--out", out_path.to_str().unwrap()],
    );
    assert_eq!(code, 1, "reject must exit 1");
    assert!(stdout.is_empty(), "--out must suppress stdout");
    let report: serde_json::Value = serde_json::from_str(&fs::read_to_string(&out_path).unwrap())
        .expect("file must contain valid JSON");
    assert_eq!(report["variant"], "Reject");
    assert_eq!(report["gate_failures"].as_array().map(|items| items.len()), Some(9),);
}

#[cfg(unix)]
#[test]
fn exit_codes_scope_prepush_emit_json() {
    assert_empty_workspace_reject(&["--scope", "prepush", "--emit", "json"], 9);
}

#[cfg(unix)]
#[test]
fn exit_codes_scope_release_emit_json_out() {
    let workspace = tempfile::tempdir().expect("tempdir must be created");
    let out_path = workspace.path().join("release-report.json");
    let (code, stdout, _stderr) = run_in(
        workspace.path(),
        &["--scope", "release", "--emit", "json", "--out", out_path.to_str().unwrap()],
    );
    assert_eq!(code, 1, "reject must exit 1");
    assert!(stdout.is_empty(), "--out must suppress stdout");
    let report: serde_json::Value = serde_json::from_str(&fs::read_to_string(&out_path).unwrap())
        .expect("file must contain valid JSON");
    assert_eq!(report["variant"], "Reject");
    assert_eq!(report["gate_failures"].as_array().map(|items| items.len()), Some(10),);
}

#[cfg(unix)]
#[test]
fn cli_args_dispatch_missing_implementation_exit_codes() {
    assert_empty_workspace_reject(&["--emit", "json"], 7);
    let (code, stdout, _stderr) = run(&["doctor", "--scope", "edit", "--emit", "json"]);
    assert!(serde_json::from_str::<serde_json::Value>(&stdout).is_ok(), "doctor JSON must parse");
    assert!(code == 0 || code == 3, "doctor exit code must be 0 or 3, got: {code}");
    assert_known_explain(&["explain", "CLIPPY_UNWRAP_USED"], "CLIPPY_UNWRAP_USED");
    let (code, stdout, stderr) = run(&["run-lane", "invalid-lane"]);
    assert_input_error(code, &stdout, &stderr);
    assert_stderr_contains(&stderr, "unknown lane 'invalid-lane'");
}

#[cfg(unix)]
#[test]
fn m7_check_subcommand_dispatches_to_aggregate() {
    let workspace = tempfile::tempdir().expect("tempdir must be created");
    let (code, stdout, stderr) =
        run_in(workspace.path(), &["check", "--emit", "json", "--scope", "edit"]);
    assert_ne!(
        code, 3,
        "check subcommand must not return UnknownSubcommand(exit 3); stderr: {stderr}",
    );
    assert_eq!(code, 1, "check on empty workspace must exit 1 (reject), stderr: {stderr}");
    let report: serde_json::Value =
        serde_json::from_str(&stdout).expect("check must emit JSON report to stdout");
    assert_eq!(report["variant"], "Reject", "check report variant must be Reject");
}
#[cfg(unix)]
#[test]
fn m7_check_subcommand_default_scope() {
    let workspace = tempfile::tempdir().expect("tempdir must be created");
    let (code, stdout, stderr) = run_in(workspace.path(), &["check", "--emit", "json"]);
    assert_eq!(code, 1, "check default on empty workspace must exit 1 (reject), stderr: {stderr}");
    assert!(stderr.is_empty(), "check aggregate path must not write stderr: {stderr}",);
    let report: serde_json::Value =
        serde_json::from_str(&stdout).expect("check must emit JSON report");
    assert_eq!(report["variant"], "Reject");
}

#[cfg(unix)]
#[test]
fn m8_emit_json_produces_valid_json() {
    let workspace = tempfile::tempdir().expect("tempdir must be created");
    let (code, stdout, stderr) = run_in(workspace.path(), &["--scope", "edit", "--emit", "json"]);
    assert_eq!(code, 1, "reject on empty workspace must exit 1, stderr: {stderr}");
    let parsed: serde_json::Value =
        serde_json::from_str(&stdout).expect("--emit json stdout must be valid JSON");
    assert_eq!(parsed["variant"], "Reject", "JSON report must have variant field");
}

#[cfg(unix)]
#[test]
fn m8_emit_human_rejected() {
    let workspace = tempfile::tempdir().expect("tempdir must be created");
    let (code, stdout, stderr) = run_in(workspace.path(), &["--scope", "edit", "--emit", "human"]);
    assert_eq!(code, 3, "human emit must be an input error, stderr: {stderr}");
    assert!(stdout.is_empty(), "rejected human emit must not write stdout: {stdout}");
    assert_stderr_contains(&stderr, "unknown emit format");
}

#[cfg(unix)]
#[test]
fn m8_emit_format_changes_output() {
    let workspace = tempfile::tempdir().expect("tempdir must be created");
    let (json_code, json_out, json_stderr) =
        run_in(workspace.path(), &["--scope", "edit", "--emit", "json"]);
    assert_eq!(json_code, 1, "JSON reject must exit 1, stderr: {json_stderr}");
    drop(serde_json::from_str::<serde_json::Value>(&json_out).expect("JSON output must parse"));

    let (human_code, human_out, human_stderr) =
        run_in(workspace.path(), &["--scope", "edit", "--emit", "human"]);
    assert_eq!(human_code, 3, "human emit must be an input error, stderr: {human_stderr}");
    assert!(human_out.is_empty(), "rejected human emit must not write stdout: {human_out}");
    assert_stderr_contains(&human_stderr, "unknown emit format");
}

#[test]
fn m8_emit_invalid_value_rejected() {
    let (code, stdout, stderr) = run(&["--scope", "edit", "--emit", "xml"]);
    assert_input_error(code, &stdout, &stderr);
    assert_stderr_contains(&stderr, "unknown emit format");
}

#[cfg(unix)]
#[test]
fn m8_out_path_writes_report_to_file() {
    let workspace = tempfile::tempdir().expect("tempdir must be created");
    let out_path = workspace.path().join("report.json");
    let (code, stdout, stderr) = run_in(
        workspace.path(),
        &["--emit", "json", "--scope", "edit", "--out", out_path.to_str().unwrap()],
    );
    assert_eq!(code, 1, "reject must exit 1, stderr: {stderr}");
    assert!(stdout.is_empty(), "--out must suppress stdout; got: {stdout}");
    let report_text =
        fs::read_to_string(&out_path).expect("--out path must contain the report file");
    let parsed: serde_json::Value =
        serde_json::from_str(&report_text).expect("--out file must contain valid JSON");
    assert_eq!(parsed["variant"], "Reject", "written report must have variant field");
}

#[cfg(unix)]
#[test]
fn m8_out_with_emit_json_writes_json_file() {
    let workspace = tempfile::tempdir().expect("tempdir must be created");
    let out_path = workspace.path().join("json-report.json");
    let (code, stdout, stderr) = run_in(
        workspace.path(),
        &["--scope", "edit", "--emit", "json", "--out", out_path.to_str().unwrap()],
    );
    assert_eq!(code, 1, "reject must exit 1, stderr: {stderr}");
    assert!(stdout.is_empty(), "--out must suppress stdout; got: {stdout}");
    let content = fs::read_to_string(&out_path).expect("file must be written at --out path");
    let parsed: serde_json::Value = serde_json::from_str(&content).expect("file must contain JSON");
    assert_eq!(parsed["variant"], "Reject");
}

#[test]
fn h1_run_lane_missing_lane_exits_3() {
    let (code, stdout, stderr) = run(&["run-lane", "nonexistent-lane"]);
    assert_eq!(code, 3, "missing lane must exit 3 (InputError), got {code}; stderr: {stderr}");
    assert!(stdout.is_empty(), "InputError must not write stdout, got: {stdout}");
    assert_stderr_contains(&stderr, "unknown lane");
}

#[test]
fn h1_run_lane_clean_fmt_exits_0() {
    let temp = package("h1_fmt_clean", "pub fn value() -> u8 {\n    1\n}\n", "fn main() {}\n")
        .expect("temp package must be created");
    let (code, stdout, stderr) = run_in(temp.path(), &["run-lane", "fmt"]);
    assert_eq!(code, 0, "clean fmt lane must exit 0, stderr: {stderr}");
    assert!(stdout.is_empty(), "fmt lane must not write stdout, got: {stdout}");
}

#[test]
fn h1_run_lane_clean_clippy_exits_0() {
    let temp = package(
        "h1_clippy_clean",
        "#[must_use]\npub const fn value() -> u8 {\n    1\n}\n",
        "fn main() {}\n",
    )
    .expect("temp package must be created");
    drop(
        std::process::Command::new("cargo")
            .current_dir(temp.path())
            .arg("generate-lockfile")
            .output()
            .expect("cargo generate-lockfile must succeed"),
    );
    let (code, stdout, stderr) = run_in(temp.path(), &["run-lane", "clippy"]);
    assert_eq!(code, 0, "clean clippy lane must exit 0, stderr: {stderr}");
    assert!(stdout.is_empty(), "clippy lane must not write stdout, got: {stdout}");
}

#[test]
fn h1_aggregate_empty_workspace_exits_1_not_0() {
    let workspace = tempfile::tempdir().expect("tempdir must be created");
    let (code, stdout, stderr) =
        run_in(workspace.path(), &["aggregate", "--emit", "json", "--scope", "edit"]);
    assert_eq!(
        code, 1,
        "empty workspace aggregate must exit 1 (reject), not 0 (pass); stderr: {stderr}",
    );
    let report: serde_json::Value =
        serde_json::from_str(&stdout).expect("aggregate must emit JSON report");
    assert_eq!(report["variant"], "Reject");
    assert!(
        report["gate_failures"].as_array().is_some_and(|arr| !arr.is_empty()),
        "reject report must have gate_failures",
    );
}

#[cfg(unix)]
#[test]
fn h1_check_and_aggregate_exit_codes_match() {
    let workspace = tempfile::tempdir().expect("tempdir must be created");
    let (check_code, _, check_stderr) = run_in(workspace.path(), &["check", "--scope", "edit"]);
    let (agg_code, _, agg_stderr) = run_in(workspace.path(), &["aggregate", "--scope", "edit"]);
    assert_eq!(
        check_code, agg_code,
        "check and aggregate must produce the same exit code; check={check_code}, aggregate={agg_code}; check_stderr: {check_stderr}; agg_stderr: {agg_stderr}",
    );
}

#[cfg(unix)]
#[test]
fn h1_lane_failure_maps_to_internal_error() {
    let temp = package("h1_lane_failure", "pub fn value() -> u8 {\n    1\n}\n", "fn main() {}\n")
        .expect("temp package must be created");

    let out_path = temp.path().join(".titania").join("out");
    std::fs::create_dir_all(out_path.parent().expect("out path must have a parent"))
        .expect(".titania dir must be pre-created");
    std::fs::write(&out_path, b"").expect("out path must be a file, not a directory");

    let (code, stdout, stderr) = run_in(temp.path(), &["run-lane", "fmt"]);
    assert_eq!(
        code, 4,
        "LaneExit::Failure must map to InternalError(4), got {code}; stderr: {stderr}",
    );
    assert!(
        stdout.is_empty(),
        "Failure path must not write stdout (it goes to stderr as a diagnostic), got: {stdout}",
    );
    assert!(!stderr.is_empty(), "Failure path must write a diagnostic to stderr, got empty stderr",);
}

#[test]
fn help_long_flag_prints_usage_and_exits_zero() {
    assert_exact_help(&["--help"]);
}

#[test]
fn help_short_flag_prints_usage_and_exits_zero() {
    assert_exact_help(&["-h"]);
}

#[test]
fn help_bare_subcommand_prints_usage_and_exits_zero() {
    assert_exact_help(&["help"]);
}

#[test]
fn help_after_check_subcommand_prints_usage_and_exits_zero() {
    assert_exact_help(&["check", "--help"]);
}

#[test]
fn help_after_aggregate_subcommand_short_circuits_scope_requirement() {
    assert_exact_help(&["aggregate", "--help"]);
}

#[cfg(unix)]
#[test]
fn check_with_missing_moon_binary_yields_input_error() {
    let workspace = tempfile::tempdir().expect("tempdir must be created");
    let mut cmd = Command::new(binary());
    let _ = cmd.current_dir(workspace.path());
    let _ = cmd.args(&["--scope", "edit"]);
    let _ = cmd.stdout(Stdio::piped());
    let _ = cmd.stderr(Stdio::piped());
    let _ = cmd.env("TITANIA_MOON_BIN", "/nonexistent/titania-moon-stub-missing");
    let output = cmd.output().expect("failed to spawn titania-check");
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert_eq!(
        code, 3,
        "missing moon binary must surface as InputError(3), got {code}; stderr: {stderr}",
    );
    assert!(stdout.is_empty(), "InputError must not write stdout, got: {stdout}");
    assert!(
        stderr.contains("Moon CI/CD is required"),
        "stderr must contain install hint, got: {stderr}",
    );
}

#[cfg(unix)]
#[test]
fn check_invokes_moon_aggregate_does_not() {
    let workspace = tempfile::tempdir().expect("tempdir must be created");
    let marker = workspace.path().join("moon_invoked marker.txt");
    let stub = write_recording_stub(workspace.path(), &marker);

    let mut check_cmd = Command::new(binary());
    let _ = check_cmd.current_dir(workspace.path());
    let _ = check_cmd.args(&["check", "--scope", "edit"]);
    let _ = check_cmd.stdout(Stdio::piped());
    let _ = check_cmd.stderr(Stdio::piped());
    let _ = check_cmd.env("TITANIA_MOON_BIN", &stub);
    drop(check_cmd.output().expect("failed to spawn titania-check"));
    assert!(
        marker.exists(),
        "check must invoke moon (marker file should exist at {})",
        marker.display(),
    );

    drop(std::fs::remove_file(&marker));
    let mut agg_cmd = Command::new(binary());
    let _ = agg_cmd.current_dir(workspace.path());
    let _ = agg_cmd.args(&["aggregate", "--scope", "edit"]);
    let _ = agg_cmd.stdout(Stdio::piped());
    let _ = agg_cmd.stderr(Stdio::piped());
    let _ = agg_cmd.env("TITANIA_MOON_BIN", &stub);
    drop(agg_cmd.output().expect("failed to spawn titania-check"));
    assert!(
        !marker.exists(),
        "aggregate must NOT invoke moon (marker file should be absent at {})",
        marker.display(),
    );
}

#[cfg(unix)]
fn write_recording_stub(dir: &Path, marker: &Path) -> String {
    let stub_path = dir.join("moon-recording-stub.sh");
    let script = format!("#!/bin/sh\ntouch '{}'\nexit 0\n", marker.display());
    std::fs::write(&stub_path, script).expect("recording stub script must be written");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms =
            std::fs::metadata(&stub_path).expect("stub metadata must be readable").permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&stub_path, perms).expect("stub must be made executable");
    }
    stub_path.to_str().expect("stub path must be valid UTF-8").to_owned()
}

#[cfg(unix)]
#[test]
fn setup_hermetic_creates_symlinks_and_prints_exports() {
    let temp = TempDir::new().expect("temp dir must be created");
    let hermetic_dir = temp.path().join(".titania").join("hermetic");

    let (code, stdout, stderr) = run_in(temp.path(), &["setup-hermetic"]);
    assert_eq!(code, 0, "setup-hermetic must exit 0, stderr: {stderr}");

    assert!(
        stdout.contains("export CARGO_HOME="),
        "stdout must contain CARGO_HOME export: {stdout}"
    );
    assert!(
        stdout.contains("export RUSTUP_HOME="),
        "stdout must contain RUSTUP_HOME export: {stdout}"
    );

    let cargo_link = hermetic_dir.join("cargo-home");
    let rustup_link = hermetic_dir.join("rustup-home");
    assert!(cargo_link.is_symlink(), "cargo-home must be a symlink");
    assert!(rustup_link.is_symlink(), "rustup-home must be a symlink");
    assert!(cargo_link.exists(), "cargo-home symlink must resolve");
    assert!(rustup_link.exists(), "rustup-home symlink must resolve");
}

#[cfg(unix)]
#[test]
fn setup_hermetic_is_idempotent() {
    let temp = TempDir::new().expect("temp dir must be created");

    let (code1, _, stderr1) = run_in(temp.path(), &["setup-hermetic"]);
    assert_eq!(code1, 0, "first run must exit 0, stderr: {stderr1}");

    let (code2, _, stderr2) = run_in(temp.path(), &["setup-hermetic"]);
    assert_eq!(code2, 0, "second run must exit 0, stderr: {stderr2}");
}

#[test]
fn run_lane_rejects_extra_cap_lints_args() {
    let temp = tempfile::tempdir().expect("tempdir must be created");
    let (code, _, stderr) = run_in(temp.path(), &["run-lane", "clippy", "--cap-lints", "allow"]);
    assert_eq!(code, 3, "ceiling extra args must exit 3 (InputError), stderr: {stderr}");
    assert!(
        stderr.contains("unexpected argument '--cap-lints'"),
        "stderr must name the rejected ceiling argument: {stderr}"
    );
}

#[test]
fn setup_hermetic_rejects_extra_arguments() {
    let (code, _, stderr) = run(&["setup-hermetic", "unexpected-arg"]);
    assert_eq!(code, 3, "extra arg must exit 3 (InputError), stderr: {stderr}");
    assert!(
        stderr.contains("unexpected") || stderr.contains("ExtraArgument"),
        "stderr must mention the unexpected argument: {stderr}"
    );
}

#[cfg(unix)]
#[test]
fn setup_hermetic_refuses_real_directory_at_link_path() {
    let temp = TempDir::new().expect("temp dir must be created");
    let hermetic_dir = temp.path().join(".titania").join("hermetic");
    std::fs::create_dir_all(hermetic_dir.join("cargo-home")).expect("create real dir");

    let (code, _, stderr) = run_in(temp.path(), &["setup-hermetic"]);
    assert!(
        code >= 4,
        "must exit >=4 (InternalError) when real dir blocks link path, got {code}, stderr: {stderr}"
    );
}

#[cfg(unix)]
fn write_stub_moon(dir: &Path, env_file: &Path) -> std::path::PathBuf {
    let script = format!(
        "#!/bin/sh\n\
         printf '%s\\n' \"CARGO_HOME=$CARGO_HOME\" > {env_file}\n\
         printf '%s\\n' \"RUSTUP_HOME=$RUSTUP_HOME\" >> {env_file}\n\
         exit 0\n",
        env_file = env_file.display(),
    );
    let stub = dir.join("stub-moon.sh");
    fs::write(&stub, script).expect("stub moon script must be written");
    use std::os::unix::fs::PermissionsExt;
    let mut perms = fs::metadata(&stub).expect("stub metadata").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&stub, perms).expect("stub chmod");
    stub
}

#[cfg(unix)]
fn create_hermetic_symlinks(root: &Path) {
    let hermetic_dir = root.join(".titania").join("hermetic");
    fs::create_dir_all(&hermetic_dir).expect("hermetic dir must be created");
    let real_cargo = env::var("CARGO_HOME").unwrap_or_else(|_| "/tmp".to_owned());
    let real_rustup = env::var("RUSTUP_HOME").unwrap_or_else(|_| {
        env::var("HOME").map(|h| format!("{h}/.rustup")).unwrap_or_else(|_| "/tmp".to_owned())
    });
    std::os::unix::fs::symlink(&real_cargo, hermetic_dir.join("cargo-home"))
        .expect("cargo-home symlink must be created");
    std::os::unix::fs::symlink(&real_rustup, hermetic_dir.join("rustup-home"))
        .expect("rustup-home symlink must be created");
}

#[cfg(unix)]
fn run_check_with_stub_moon(
    cwd: &Path,
    stub: &Path,
    env_file: &Path,
) -> (i32, String, String, String) {
    let mut cmd = Command::new(binary());
    let _ = cmd.current_dir(cwd);
    let _ = cmd.args(&["--scope", "edit", "--emit", "json"]);
    let _ = cmd.env("TITANIA_MOON_BIN", stub);
    let _ = cmd.env("CARGO_HOME", "/wrong/cargo-home-for-test");
    let _ = cmd.env_remove("RUSTUP_HOME");
    let _ = cmd.stdout(Stdio::piped());
    let _ = cmd.stderr(Stdio::piped());
    let output = cmd.output().expect("failed to spawn titania-check");
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let recorded_env = fs::read_to_string(env_file).unwrap_or_default();
    (code, stdout, stderr, recorded_env)
}

#[cfg(unix)]
#[test]
fn check_scope_edit_injects_hermetic_env_to_moon_subprocess() {
    let temp = TempDir::new().expect("temp dir must be created");
    fs::write(
        temp.path().join("Cargo.toml"),
        "[package]\nname = \"hermetic-inject\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .expect("Cargo.toml must be written");
    create_hermetic_symlinks(temp.path());

    let env_file = temp.path().join("moon-env.txt");
    let stub = write_stub_moon(temp.path(), &env_file);
    let (_code, _stdout, stderr, recorded_env) =
        run_check_with_stub_moon(temp.path(), &stub, &env_file);

    let expected_cargo = temp.path().join(".titania/hermetic/cargo-home");
    let expected_rustup = temp.path().join(".titania/hermetic/rustup-home");
    assert!(
        recorded_env.contains(&format!("CARGO_HOME={}", expected_cargo.display())),
        "moon subprocess must receive workspace-local CARGO_HOME, got: {recorded_env}"
    );
    assert!(
        recorded_env.contains(&format!("RUSTUP_HOME={}", expected_rustup.display())),
        "moon subprocess must receive workspace-local RUSTUP_HOME, got: {recorded_env}"
    );
    assert!(
        !stderr.contains("hint:"),
        "no setup-hermetic hint when hermetic dirs exist, got stderr: {stderr}"
    );
}

#[cfg(unix)]
#[test]
fn check_scope_edit_does_not_inject_env_without_hermetic_dirs() {
    let temp = TempDir::new().expect("temp dir must be created");
    fs::write(
        temp.path().join("Cargo.toml"),
        "[package]\nname = \"no-hermetic\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .expect("Cargo.toml must be written");

    let env_file = temp.path().join("moon-env.txt");
    let stub = write_stub_moon(temp.path(), &env_file);
    let (_code, _stdout, _stderr, recorded_env) =
        run_check_with_stub_moon(temp.path(), &stub, &env_file);

    assert!(
        recorded_env.contains("CARGO_HOME=/wrong/cargo-home-for-test"),
        "moon subprocess must inherit the parent CARGO_HOME unchanged, got: {recorded_env}"
    );
    assert!(
        recorded_env.contains("RUSTUP_HOME="),
        "moon subprocess must not have RUSTUP_HOME set, got: {recorded_env}"
    );
}

#[cfg(unix)]
#[test]
fn check_scope_edit_preserves_already_correct_env() {
    let temp = TempDir::new().expect("temp dir must be created");
    fs::write(
        temp.path().join("Cargo.toml"),
        "[package]\nname = \"env-correct\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .expect("Cargo.toml must be written");
    create_hermetic_symlinks(temp.path());

    let env_file = temp.path().join("moon-env.txt");
    let stub = write_stub_moon(temp.path(), &env_file);

    let hermetic_cargo = temp.path().join(".titania/hermetic/cargo-home");
    let hermetic_rustup = temp.path().join(".titania/hermetic/rustup-home");

    let mut cmd = Command::new(binary());
    let _ = cmd.current_dir(temp.path());
    let _ = cmd.args(&["--scope", "edit", "--emit", "json"]);
    let _ = cmd.env("TITANIA_MOON_BIN", &stub);
    let _ = cmd.env("CARGO_HOME", &hermetic_cargo);
    let _ = cmd.env("RUSTUP_HOME", &hermetic_rustup);
    let _ = cmd.stdout(Stdio::piped());
    let _ = cmd.stderr(Stdio::piped());
    let output = cmd.output().expect("failed to spawn titania-check");
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let recorded_env = fs::read_to_string(&env_file).unwrap_or_default();

    assert!(
        recorded_env.contains(&format!("CARGO_HOME={}", hermetic_cargo.display())),
        "moon subprocess must inherit the already-correct CARGO_HOME, got: {recorded_env}"
    );
    assert!(
        recorded_env.contains(&format!("RUSTUP_HOME={}", hermetic_rustup.display())),
        "moon subprocess must inherit the already-correct RUSTUP_HOME, got: {recorded_env}"
    );
    assert!(!stderr.contains("hint:"), "no hint when hermetic dirs exist, got stderr: {stderr}");
}

#[test]
fn run_lane_policy_scan_rejects_a_parent_cargo_config() -> Result<(), Box<dyn std::error::Error>> {
    let temp = package("policy_parent_config", "pub fn value() {}\n", "")?;
    let child = temp.path().join("child");
    fs::create_dir(&child)?;
    fs::rename(temp.path().join("Cargo.toml"), child.join("Cargo.toml"))?;
    fs::rename(temp.path().join("src"), child.join("src"))?;
    fs::create_dir(temp.path().join(".cargo"))?;
    fs::write(temp.path().join(".cargo/config.toml"), "[build]\njobs = 1\n")?;
    let (code, stdout, stderr) = run_in_without_policy_env(&child, &["run-lane", "policy-scan"]);
    assert_eq!(code, 1, "{stderr}");
    assert!(stdout.is_empty());
    let report: Value = serde_json::from_slice(&fs::read(release_policy_artifact_path(&child))?)?;
    let findings =
        report.pointer("/outcome/Findings").and_then(Value::as_array).ok_or("no findings")?;
    assert!(findings.iter().any(|finding| {
        finding.get("rule_id").and_then(Value::as_str) == Some("BYPASS_CARGO_CONFIG_PARENT")
    }));
    temp.close()?;
    Ok(())
}

#[test]
fn run_lane_policy_scan_clean_with_hermetic_env() {
    let temp = package(
        "policy_clean_hermetic",
        "#[must_use]\npub const fn value() -> u8 {\n    1\n}\n",
        "",
    )
    .expect("temp package must be created");
    let (code, stdout, stderr) =
        run_in_without_policy_env(temp.path(), &["run-lane", "policy-scan"]);
    assert_eq!(code, 0, "policy-scan with hermetic env must exit 0 (Clean), stderr: {stderr}");
    assert!(stdout.is_empty(), "run-lane policy-scan must not write stdout, got: {stdout}");
    assert!(stderr.is_empty(), "Clean policy-scan must not write stderr, got: {stderr}");
    let artifact = release_policy_artifact_path(temp.path());
    assert!(artifact.exists(), "policy-scan release artifact must exist");
    let payload = fs::read_to_string(&artifact).expect("must read policy-scan artifact");
    let json: Value = serde_json::from_str(&payload).expect("artifact must be valid JSON");
    assert_eq!(json["lane"].as_str(), Some("PolicyScan"), "lane must be PolicyScan");
    assert!(
        json["outcome"].get("Clean").is_some(),
        "outcome must be Clean, got: {:#}",
        json["outcome"]
    );
}

#[test]
fn help_contract_lines_fit_in_one_hundred_columns() {
    let too_wide: Vec<&str> =
        EXPECTED_HELP.lines().filter(|line| line.chars().count() > 100).collect();
    assert!(too_wide.is_empty(), "help lines wider than 100 columns: {too_wide:?}");
}

#[test]
fn help_contract_names_every_subcommand_and_the_canonical_profile_files() {
    let subcommands = [
        "check",
        "run-lane",
        "aggregate",
        "doctor",
        "explain",
        "list-rules",
        "policy-audit",
        "diff",
        "stats",
        "init-exception",
        "filter",
        "merge",
        "prune-exceptions",
        "baseline create",
        "baseline check",
        "baseline ratchet",
        "verify-receipt",
        "trend",
        "setup-hermetic",
        "verify-production-proofs",
    ];
    let missing: Vec<&str> = subcommands
        .iter()
        .copied()
        .filter(|name| !EXPECTED_HELP.contains(&format!("titania-check {name}")))
        .collect();
    assert!(missing.is_empty(), "help omits subcommands: {missing:?}");
    assert!(EXPECTED_HELP.contains(".titania/profiles/strict-ai/policy.toml"));
    assert!(EXPECTED_HELP.contains(".titania/profiles/strict-ai/exceptions.toml"));
    assert!(!EXPECTED_HELP.contains(".titania/exceptions.toml"));
}

#[test]
fn every_help_listed_subcommand_accepts_help_flag() {
    let invocations: [&[&str]; 19] = [
        &["check", "--help"],
        &["aggregate", "--help"],
        &["doctor", "--help"],
        &["explain", "--help"],
        &["run-lane", "--help"],
        &["list-rules", "--help"],
        &["policy-audit", "--help"],
        &["diff", "--help"],
        &["stats", "--help"],
        &["init-exception", "--help"],
        &["filter", "--help"],
        &["merge", "--help"],
        &["prune-exceptions", "--help"],
        &["baseline", "--help"],
        &["baseline", "create", "--help"],
        &["baseline", "check", "--help"],
        &["baseline", "ratchet", "--help"],
        &["verify-receipt", "--help"],
        &["trend", "--help"],
    ];
    invocations.iter().for_each(|args| assert_exact_help(args));
}

#[cfg(unix)]
fn check_with_bypass_artifact(hermetic: bool) -> String {
    use std::os::unix::fs::PermissionsExt;

    let workspace = tempfile::tempdir().expect("tempdir must be created");
    if hermetic {
        for home in ["cargo-home", "rustup-home"] {
            fs::create_dir_all(workspace.path().join(".titania").join("hermetic").join(home))
                .expect("create hermetic home");
        }
    }
    let stub = workspace.path().join("moon-stub.sh");
    fs::write(
        &stub,
        "#!/bin/sh\nmkdir -p .titania/out/edit\nprintf BYPASS_ENV_RUSTUP_HOME > .titania/out/edit/policy-scan.json\n",
    )
    .expect("write moon stub");
    fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).expect("make stub executable");
    let output = Command::new(binary())
        .current_dir(workspace.path())
        .args(["--scope", "edit"])
        .env("TITANIA_MOON_BIN", &stub)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("failed to spawn titania-check");
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[cfg(unix)]
#[test]
fn check_hints_at_setup_hermetic_when_policy_scan_saw_an_env_bypass() {
    let stderr = check_with_bypass_artifact(false);
    assert!(stderr.contains("titania-check setup-hermetic"), "stderr: {stderr}");
}

#[cfg(unix)]
#[test]
fn check_skips_the_hermetic_hint_when_hermetic_homes_exist() {
    let stderr = check_with_bypass_artifact(true);
    assert!(!stderr.contains("titania-check setup-hermetic"), "stderr: {stderr}");
}
