use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use tempfile::{TempDir, tempdir};

const REJECT_REPORT: &str = r#"{"variant":"Reject","scope":"Edit","code_findings":[{"lane":"AstGrep","rule_id":"BYPASS_ALLOW_ATTR","effect":"Reject","location":{"Span":{"file":"src/a.rs","line_start":4,"col_start":0,"line_end":4,"col_end":10}},"message":"allow"}],"gate_failures":[],"per_lane":[]}"#;

fn titania_bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_titania-check"))
}

fn run(args: &[&str]) -> Output {
    titania_bin().args(args).output().expect("run titania-check")
}

fn path_str(path: &Path) -> &str {
    path.to_str().expect("utf-8 path")
}

fn write_file(dir: &TempDir, name: &str, content: &str) -> PathBuf {
    let path = dir.path().join(name);
    fs::write(&path, content).expect("write file");
    path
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

fn pass_report(dir: &TempDir) -> serde_json::Value {
    write_clean_edit_workspace(dir.path());
    let out = titania_bin()
        .current_dir(dir.path())
        .args(["aggregate", "--scope", "edit", "--emit", "json"])
        .output()
        .expect("run aggregate");
    assert_eq!(out.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).expect("pass report")
}

fn write_json(dir: &TempDir, name: &str, value: &serde_json::Value) -> PathBuf {
    write_file(dir, name, &serde_json::to_string(value).expect("serialize"))
}

fn verify_json(path: &Path) -> (Option<i32>, serde_json::Value) {
    let out = run(&["verify-receipt", path_str(path), "--emit", "json"]);
    let value = serde_json::from_slice(&out.stdout).expect("verify json");
    (out.status.code(), value)
}

fn issues_text(value: &serde_json::Value) -> String {
    value["issues"].as_array().map_or_else(String::new, |items| {
        items.iter().filter_map(serde_json::Value::as_str).collect::<Vec<_>>().join("\n")
    })
}

fn assert_input_error(out: &Output) {
    assert_eq!(
        out.status.code(),
        Some(3),
        "stdout: {} stderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("not a Titania report"), "stderr: {stderr}");
    assert!(out.stdout.is_empty(), "stdout: {}", String::from_utf8_lossy(&out.stdout));
}

#[test]
fn verify_receipt_accepts_untampered_aggregate_pass_report() {
    let tmp = tempdir().expect("tempdir");
    let report = pass_report(&tmp);
    let path = write_json(&tmp, "pass.json", &report);

    let (code, value) = verify_json(&path);

    assert_eq!(code, Some(0), "issues: {}", issues_text(&value));
    assert_eq!(value["valid"].as_bool(), Some(true));
    assert_eq!(value["lane_count"].as_u64(), Some(7));
}

#[test]
fn verify_receipt_rejects_pass_receipt_missing_required_scope_lanes() {
    let tmp = tempdir().expect("tempdir");
    let mut report = pass_report(&tmp);
    let lanes = report["receipt"]["lanes"].as_array().expect("lanes").clone();
    report["receipt"]["lanes"] =
        serde_json::Value::Array(lanes.into_iter().take(1).collect::<Vec<_>>());
    let path = write_json(&tmp, "one-lane.json", &report);

    let (code, value) = verify_json(&path);

    assert_eq!(code, Some(1));
    assert_eq!(value["valid"].as_bool(), Some(false));
    let issues = issues_text(&value);
    assert!(issues.contains("missing required Edit lane `PolicyScan`"), "issues: {issues}");
    assert!(issues.contains("missing required Edit lane `Compile`"), "issues: {issues}");
}

#[test]
fn verify_receipt_rejects_scope_that_does_not_match_receipt_lanes() {
    let tmp = tempdir().expect("tempdir");
    let mut report = pass_report(&tmp);
    report["receipt"]["scope"] = serde_json::Value::String(String::from("Release"));
    let path = write_json(&tmp, "release.json", &report);

    let (code, value) = verify_json(&path);

    assert_eq!(code, Some(1));
    let issues = issues_text(&value);
    assert!(issues.contains("missing required Release lane `Build`"), "issues: {issues}");
}

#[test]
fn verify_receipt_rejects_lane_outside_the_scope_gate() {
    let tmp = tempdir().expect("tempdir");
    let mut report = pass_report(&tmp);
    let extra = serde_json::json!({
        "lane": "Kani",
        "evidence_digest": "a".repeat(64),
        "clean": true
    });
    report["receipt"]["lanes"].as_array_mut().expect("lanes").push(extra);
    let path = write_json(&tmp, "extra-lane.json", &report);

    let (code, value) = verify_json(&path);

    assert_eq!(code, Some(1));
    let issues = issues_text(&value);
    assert!(issues.contains("lane `Kani` is not part of the Edit gate"), "issues: {issues}");
}

#[test]
fn verify_receipt_rejects_unknown_receipt_scope() {
    let tmp = tempdir().expect("tempdir");
    let mut report = pass_report(&tmp);
    report["receipt"]["scope"] = serde_json::Value::String(String::from("Nightly"));
    let path = write_json(&tmp, "nightly.json", &report);

    let (code, value) = verify_json(&path);

    assert_eq!(code, Some(1));
    let issues = issues_text(&value);
    assert!(
        issues.contains("receipt scope `Nightly` is not a known gate scope"),
        "issues: {issues}"
    );
}

#[test]
fn merge_rejects_empty_object_instead_of_reporting_pass() {
    let tmp = tempdir().expect("tempdir");
    let empty = write_file(&tmp, "empty.json", "{}");

    assert_input_error(&run(&["merge", path_str(&empty)]));
}

#[test]
fn merge_rejects_unknown_variant_alongside_a_real_report() {
    let tmp = tempdir().expect("tempdir");
    let real = write_file(&tmp, "real.json", REJECT_REPORT);
    let bogus = write_file(&tmp, "bogus.json", r#"{"variant":"Bogus","code_findings":[]}"#);

    assert_input_error(&run(&["merge", path_str(&real), path_str(&bogus)]));
}

#[test]
fn merge_of_real_reports_still_succeeds() {
    let tmp = tempdir().expect("tempdir");
    let real = write_file(&tmp, "real.json", REJECT_REPORT);

    let out = run(&["merge", path_str(&real), path_str(&real)]);

    assert_eq!(out.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let merged: serde_json::Value = serde_json::from_slice(&out.stdout).expect("merged");
    assert_eq!(merged["variant"].as_str(), Some("Reject"));
    assert_eq!(merged["code_findings"].as_array().map(Vec::len), Some(1));
}

#[test]
fn diff_rejects_non_report_json_even_with_fail_on_regression() {
    let tmp = tempdir().expect("tempdir");
    let junk = write_file(&tmp, "junk.json", "[1, 2]");
    let real = write_file(&tmp, "real.json", REJECT_REPORT);

    assert_input_error(&run(&["diff", path_str(&junk), path_str(&junk), "--fail-on-regression"]));
    assert_input_error(&run(&["diff", path_str(&real), path_str(&junk)]));
}

#[test]
fn stats_rejects_report_without_variant() {
    let tmp = tempdir().expect("tempdir");
    let junk = write_file(&tmp, "junk.json", r#"{"code_findings":[]}"#);

    assert_input_error(&run(&["stats", path_str(&junk)]));
}

#[test]
fn filter_rejects_non_report_json() {
    let tmp = tempdir().expect("tempdir");
    let junk = write_file(&tmp, "junk.json", "\"text\"");

    assert_input_error(&run(&["filter", path_str(&junk), "--rule", "BYPASS"]));
}

#[test]
fn trend_rejects_non_report_json_in_series() {
    let tmp = tempdir().expect("tempdir");
    let real = write_file(&tmp, "real.json", REJECT_REPORT);
    let junk = write_file(&tmp, "junk.json", "{}");

    assert_input_error(&run(&["trend", path_str(&real), path_str(&junk)]));
}

#[test]
fn baseline_commands_reject_non_report_json() {
    let tmp = tempdir().expect("tempdir");
    let real = write_file(&tmp, "real.json", REJECT_REPORT);
    let junk = write_file(&tmp, "junk.json", "{}");
    let base = tmp.path().join("baseline.json");

    assert_input_error(&run(&["baseline", "create", path_str(&junk)]));

    let created = run(&["baseline", "create", path_str(&real), "--out", path_str(&base)]);
    assert_eq!(created.status.code(), Some(0));

    assert_input_error(&run(&["baseline", "check", path_str(&base), path_str(&junk)]));
    assert_input_error(&run(&["baseline", "ratchet", path_str(&base), path_str(&junk)]));
}

#[test]
fn verify_receipt_rejects_pass_report_carrying_code_findings() {
    let tmp = tempdir().expect("tempdir");
    let mut report = pass_report(&tmp);
    let reject: serde_json::Value = serde_json::from_str(REJECT_REPORT).expect("reject");
    report["code_findings"] = reject["code_findings"].clone();
    let path = write_json(&tmp, "pass-with-findings.json", &report);

    let (code, value) = verify_json(&path);

    assert_eq!(code, Some(1));
    assert_eq!(value["valid"].as_bool(), Some(false));
    let issues = issues_text(&value);
    assert!(issues.contains("Pass report carries 1 code finding"), "issues: {issues}");
}

#[test]
fn verify_receipt_rejects_pass_report_carrying_gate_failures() {
    let tmp = tempdir().expect("tempdir");
    let mut report = pass_report(&tmp);
    report["gate_failures"] =
        serde_json::json!([{ "InfraFailure": { "tool": "cargo", "reason": "compile failed" } }]);
    let path = write_json(&tmp, "pass-with-gates.json", &report);

    let (code, value) = verify_json(&path);

    assert_eq!(code, Some(1));
    let issues = issues_text(&value);
    assert!(issues.contains("Pass report carries 1 gate failure"), "issues: {issues}");
}

#[test]
fn verify_receipt_rejects_pass_report_with_failed_per_lane_outcome() {
    let tmp = tempdir().expect("tempdir");
    let mut report = pass_report(&tmp);
    report["per_lane"][0]["outcome"] = serde_json::json!({ "Failed": { "InfraFailure": { "tool": "rustfmt", "reason": "crashed" } } });
    let path = write_json(&tmp, "pass-with-failed-lane.json", &report);

    let (code, value) = verify_json(&path);

    assert_eq!(code, Some(1));
    let issues = issues_text(&value);
    assert!(issues.contains("per_lane entry `Fmt` is not a passing outcome"), "issues: {issues}");
}

#[test]
fn verify_receipt_rejects_pass_report_with_malformed_per_lane() {
    let tmp = tempdir().expect("tempdir");
    let mut report = pass_report(&tmp);
    report["per_lane"][1] = serde_json::json!("Compile");
    let path = write_json(&tmp, "pass-with-bad-lane.json", &report);

    let (code, value) = verify_json(&path);

    assert_eq!(code, Some(1));
    let issues = issues_text(&value);
    assert!(
        issues.contains("per_lane entry at index 1 is not a valid lane entry"),
        "issues: {issues}"
    );
}

#[test]
fn verify_receipt_reports_invalid_json_as_not_a_report_with_exit_3() {
    let tmp = tempdir().expect("tempdir");
    let junk = write_file(&tmp, "junk.json", "{\"variant\":");

    let out = run(&["verify-receipt", path_str(&junk)]);

    assert_input_error(&out);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("failed to parse report JSON"), "stderr: {stderr}");
    assert!(stderr.contains(path_str(&junk)), "stderr: {stderr}");
}

#[test]
fn verify_receipt_treats_json_that_is_not_a_pass_report_as_invalid_receipt() {
    let tmp = tempdir().expect("tempdir");
    let empty = write_file(&tmp, "empty.json", "{}");

    let (code, value) = verify_json(&empty);

    assert_eq!(code, Some(1));
    assert!(issues_text(&value).contains("report variant is `Unknown`"));
}
