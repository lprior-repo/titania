use std::{fs, path::Path, process::Command};

use tempfile::tempdir;

const PASS_REPORT: &str =
    r#"{"variant":"Pass","scope":"Edit","code_findings":[],"gate_failures":[],"per_lane":[]}"#;

fn run(args: &[&str]) -> (i32, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_titania-check"))
        .args(args)
        .output()
        .expect("spawn titania-check");
    (
        output.status.code().expect("exit code"),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn assert_input_error(args: &[&str], expected: &str) {
    let (code, stdout, stderr) = run(args);
    assert_eq!(code, 3, "args {args:?} must exit 3, stderr: {stderr}");
    assert_eq!(stdout, "", "args {args:?} must not write stdout");
    assert_eq!(stderr, format!("{expected}\n"), "args {args:?} diagnostic mismatch");
}

fn write_pass_report(dir: &Path, name: &str) -> String {
    let path = dir.join(name);
    fs::write(&path, PASS_REPORT).expect("write report");
    path.to_str().expect("utf8 path").to_owned()
}

#[test]
fn diff_flag_without_value_reports_missing_value() {
    assert_input_error(&["diff", "--emit"], "InputError: missing value for --emit");
}

#[test]
fn diff_first_error_wins_over_later_missing_value() {
    assert_input_error(&["diff", "--bogus", "--emit"], "InputError: unknown flag '--bogus'");
}

#[test]
fn diff_third_positional_is_extra_argument() {
    assert_input_error(
        &["diff", "a.json", "b.json", "c.json"],
        "InputError: unexpected argument 'c.json' for diff",
    );
}

#[test]
fn diff_single_positional_reports_missing_reports() {
    assert_input_error(
        &["diff", "a.json", "--fail-on-regression"],
        "InputError: diff requires <baseline.json> <current.json>",
    );
}

#[test]
fn stats_repeated_emit_keeps_parsing_after_first_value() {
    assert_input_error(
        &["stats", "--emit", "json", "--emit", "bogus", "r.json"],
        "InputError: unknown emit format 'bogus'",
    );
}

#[test]
fn stats_second_positional_is_extra_argument() {
    assert_input_error(
        &["stats", "a.json", "b.json"],
        "InputError: unexpected argument 'b.json' for stats",
    );
}

#[test]
fn init_exception_invalid_days_is_rejected() {
    assert_input_error(
        &["init-exception", "--rule", "R", "--days", "soon"],
        "InputError: invalid --days value 'soon'; expected non-negative integer",
    );
}

#[test]
fn init_exception_missing_review_is_reported_after_all_flags() {
    assert_input_error(
        &["init-exception", "--rule", "R", "--path", "p", "--owner", "o", "--reason", "r"],
        "InputError: missing required flag --review",
    );
}

#[test]
fn init_exception_stray_positional_is_extra_argument() {
    assert_input_error(
        &["init-exception", "--write", "stray"],
        "InputError: unexpected argument 'stray' for init-exception",
    );
}

#[test]
fn filter_trailing_flag_without_value_reports_missing_value() {
    assert_input_error(
        &["filter", "r.json", "--rule", "A", "--rule"],
        "InputError: missing value for --rule",
    );
}

#[test]
fn filter_unreadable_report_keeps_read_diagnostic() {
    let tmp = tempdir().expect("tempdir");
    let missing = tmp.path().join("absent.json");
    let missing_text = missing.to_str().expect("utf8 path");
    assert_input_error(
        &["filter", missing_text],
        &format!(
            "InputError: cannot read report {missing_text}: No such file or directory (os error 2)"
        ),
    );
}

#[test]
fn merge_out_without_value_reports_missing_value() {
    assert_input_error(&["merge", "r.json", "--out"], "InputError: missing value for --out");
}

#[test]
fn merge_without_reports_is_rejected() {
    assert_input_error(
        &["merge", "--emit", "json"],
        "InputError: merge requires at least one <report.json>",
    );
}

#[test]
fn merge_unreadable_second_report_keeps_read_diagnostic() {
    let tmp = tempdir().expect("tempdir");
    let present = write_pass_report(tmp.path(), "present.json");
    let missing = tmp.path().join("absent.json");
    let missing_text = missing.to_str().expect("utf8 path");
    assert_input_error(
        &["merge", &present, missing_text],
        &format!(
            "InputError: cannot read report {missing_text}: No such file or directory (os error 2)"
        ),
    );
}

#[test]
fn merge_repeated_out_writes_only_last_path() {
    let tmp = tempdir().expect("tempdir");
    let report = write_pass_report(tmp.path(), "r.json");
    let first = tmp.path().join("first.json");
    let last = tmp.path().join("last.json");
    let (code, stdout, stderr) = run(&[
        "merge",
        &report,
        "--out",
        first.to_str().expect("utf8 path"),
        "--out",
        last.to_str().expect("utf8 path"),
    ]);
    assert_eq!(code, 0, "stderr: {stderr}");
    assert_eq!(stdout, "");
    assert!(!first.exists(), "earlier --out must be overridden");
    let merged: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&last).expect("last out")).expect("json");
    assert_eq!(merged["merged_report_count"].as_u64(), Some(1));
}

#[test]
fn prune_repeated_write_then_bad_emit_reports_emit() {
    assert_input_error(
        &["prune-exceptions", "--write", "--write", "--emit", "bogus"],
        "InputError: unknown emit format 'bogus'",
    );
}

#[test]
fn prune_stray_positional_is_extra_argument() {
    assert_input_error(
        &["prune-exceptions", "--emit", "json", "stray"],
        "InputError: unexpected argument 'stray' for prune-exceptions",
    );
}

#[test]
fn prune_unknown_flag_after_write_is_rejected() {
    assert_input_error(
        &["prune-exceptions", "--write", "--unknown"],
        "InputError: unknown flag '--unknown'",
    );
}

#[test]
fn prune_emit_without_value_reports_missing_value() {
    assert_input_error(&["prune-exceptions", "--emit"], "InputError: missing value for --emit");
}

#[test]
fn baseline_create_second_positional_is_extra_argument() {
    assert_input_error(
        &["baseline", "create", "r.json", "other.json"],
        "InputError: unexpected argument 'other.json' for baseline create",
    );
}

#[test]
fn baseline_check_third_positional_is_extra_argument() {
    assert_input_error(
        &["baseline", "check", "a.json", "b.json", "c.json"],
        "InputError: unexpected argument 'c.json' for baseline check",
    );
}

#[test]
fn baseline_ratchet_single_positional_reports_missing_args() {
    assert_input_error(
        &["baseline", "ratchet", "a.json"],
        "InputError: baseline ratchet requires <baseline.json> <report.json>",
    );
}

#[test]
fn verify_receipt_digest_flag_without_value_reports_missing_value() {
    assert_input_error(
        &["verify-receipt", "r.json", "--expect-policy-digest"],
        "InputError: missing value for --expect-policy-digest",
    );
}

#[test]
fn trend_repeated_emit_keeps_parsing_after_first_value() {
    assert_input_error(
        &["trend", "r.json", "--emit", "json", "--emit", "sarif"],
        "InputError: unknown emit format 'sarif'",
    );
}

#[test]
fn trend_without_reports_is_rejected() {
    assert_input_error(&["trend"], "InputError: trend requires at least one <report.json>");
}

#[test]
fn trend_unreadable_report_keeps_read_diagnostic() {
    let tmp = tempdir().expect("tempdir");
    let missing = tmp.path().join("absent.json");
    let missing_text = missing.to_str().expect("utf8 path");
    assert_input_error(
        &["trend", missing_text],
        &format!(
            "InputError: cannot read report {missing_text}: No such file or directory (os error 2)"
        ),
    );
}

#[test]
fn trend_repeated_emit_uses_last_value() {
    let tmp = tempdir().expect("tempdir");
    let report = write_pass_report(tmp.path(), "r.json");
    let (code, stdout, stderr) = run(&["trend", &report, "--emit", "human", "--emit", "json"]);
    assert_eq!(code, 0, "stderr: {stderr}");
    let parsed: serde_json::Value = serde_json::from_str(&stdout).expect("trend json");
    assert_eq!(parsed["snapshot_count"].as_u64(), Some(1));
}

fn assert_help(args: &[&str]) {
    let (code, stdout, stderr) = run(args);
    assert_eq!(code, 0, "args {args:?} must print help, stderr: {stderr}");
    assert!(stdout.contains("USAGE:"), "args {args:?} must print usage, stdout: {stdout}");
    assert_eq!(stderr, "", "args {args:?} must not write stderr");
}

#[test]
fn check_flag_without_value_reports_missing_value() {
    assert_input_error(&["check", "--emit"], "InputError: missing value for --emit");
    assert_input_error(&["check", "--out"], "InputError: missing value for --out");
}

#[test]
fn check_first_error_wins_over_later_missing_value() {
    assert_input_error(&["check", "--bogus", "--emit"], "InputError: unknown flag '--bogus'");
}

#[test]
fn check_repeated_scope_keeps_parsing_after_first_value() {
    assert_input_error(
        &["check", "--scope", "edit", "--scope", "nope"],
        "InputError: unknown scope 'nope'; expected one of: edit, prepush, release",
    );
}

#[test]
fn check_emit_consumes_next_flag_as_its_value() {
    assert_input_error(
        &["check", "--emit", "--scope"],
        "InputError: unknown emit format '--scope'",
    );
}

#[test]
fn check_stray_positional_is_unknown_subcommand() {
    assert_input_error(&["check", "stray"], "InputError: unknown subcommand 'stray'");
}

#[test]
fn check_help_after_flags_prints_usage() {
    assert_help(&["check", "--scope", "edit", "--help"]);
}

#[test]
fn aggregate_without_scope_is_reported_after_all_flags() {
    assert_input_error(
        &["aggregate"],
        "InputError: aggregate requires --scope <edit|prepush|release>",
    );
    assert_input_error(
        &["aggregate", "--emit", "json"],
        "InputError: aggregate requires --scope <edit|prepush|release>",
    );
}

#[test]
fn aggregate_stray_positional_is_extra_argument() {
    assert_input_error(
        &["aggregate", "--scope", "edit", "stray"],
        "InputError: unexpected argument 'stray' for aggregate",
    );
}

#[test]
fn aggregate_scope_consumes_next_flag_as_its_value() {
    assert_input_error(
        &["aggregate", "--scope", "--emit"],
        "InputError: unknown scope '--emit'; expected one of: edit, prepush, release",
    );
}

#[test]
fn aggregate_repeated_emit_keeps_parsing_after_first_value() {
    assert_input_error(
        &["aggregate", "--scope", "edit", "--emit", "json", "--emit", "bogus"],
        "InputError: unknown emit format 'bogus'",
    );
}

#[test]
fn aggregate_first_error_wins_over_later_missing_value() {
    assert_input_error(&["aggregate", "--bogus", "--scope"], "InputError: unknown flag '--bogus'");
}

#[test]
fn aggregate_help_prints_usage() {
    assert_help(&["aggregate", "--help"]);
}

#[test]
fn doctor_flag_without_value_reports_missing_value() {
    assert_input_error(&["doctor", "--scope"], "InputError: missing value for --scope");
}

#[test]
fn doctor_repeated_emit_keeps_parsing_after_first_value() {
    assert_input_error(
        &["doctor", "--emit", "json", "--emit", "bogus"],
        "InputError: unknown emit format 'bogus'",
    );
}

#[test]
fn doctor_emit_consumes_next_flag_as_its_value() {
    assert_input_error(
        &["doctor", "--emit", "--scope"],
        "InputError: unknown emit format '--scope'",
    );
}

#[test]
fn doctor_stray_positional_is_extra_argument() {
    assert_input_error(&["doctor", "stray"], "InputError: unexpected argument 'stray' for doctor");
}

#[test]
fn doctor_repeated_scope_and_emit_use_last_values() {
    let (_code, stdout, stderr) = run(&[
        "doctor", "--scope", "release", "--scope", "edit", "--emit", "human", "--emit", "json",
    ]);
    let parsed: serde_json::Value =
        serde_json::from_str(&stdout).unwrap_or_else(|err| panic!("doctor json ({err}): {stderr}"));
    assert_eq!(parsed["scope"].as_str(), Some("edit"));
}

#[test]
fn list_rules_flag_without_value_reports_missing_value() {
    assert_input_error(&["list-rules", "--source"], "InputError: missing value for --source");
}

#[test]
fn list_rules_stray_positional_is_extra_argument() {
    assert_input_error(
        &["list-rules", "stray"],
        "InputError: unexpected argument 'stray' for list-rules",
    );
}

#[test]
fn list_rules_repeated_emit_keeps_parsing_after_first_value() {
    assert_input_error(
        &["list-rules", "--emit", "json", "--emit", "bogus"],
        "InputError: unknown emit format 'bogus'",
    );
}

#[test]
fn list_rules_repeated_prefix_and_emit_use_last_values() {
    let (code, stdout, stderr) = run(&[
        "list-rules",
        "--emit",
        "human",
        "--prefix",
        "OWNERSHIP_",
        "--prefix",
        "AI_",
        "--emit",
        "json",
    ]);
    assert_eq!(code, 0, "stderr: {stderr}");
    let parsed: serde_json::Value = serde_json::from_str(&stdout).expect("list-rules json");
    let ids = parsed["rules"]
        .as_array()
        .expect("rules array")
        .iter()
        .map(|rule| rule["rule_id"].as_str().expect("rule id").to_owned())
        .collect::<Vec<_>>();
    assert_eq!(ids, vec!["AI_LAZY_BOX_DYN_ERROR".to_owned(), "AI_SILENT_RESULT_DROP".to_owned()]);
    assert_eq!(parsed["count"].as_u64(), Some(2));
}

#[test]
fn list_rules_prefix_consumes_next_flag_as_its_value() {
    let (code, stdout, stderr) = run(&["list-rules", "--prefix", "--emit"]);
    assert_eq!(code, 0, "stderr: {stderr}");
    assert_eq!(stdout, "RULE_ID\tSOURCE\tEFFECT\tREPAIR\tDESCRIPTION\n");
}

#[test]
fn policy_audit_invalid_warn_days_is_rejected() {
    assert_input_error(
        &["policy-audit", "--warn-days", "soon"],
        "InputError: invalid --warn-days value 'soon'; expected non-negative integer",
    );
}

#[test]
fn policy_audit_repeated_warn_days_keeps_parsing_after_first_value() {
    assert_input_error(
        &["policy-audit", "--warn-days", "5", "--warn-days", "x"],
        "InputError: invalid --warn-days value 'x'; expected non-negative integer",
    );
}

#[test]
fn policy_audit_flag_without_value_reports_missing_value() {
    assert_input_error(&["policy-audit", "--emit"], "InputError: missing value for --emit");
}

#[test]
fn policy_audit_stray_positional_is_extra_argument() {
    assert_input_error(
        &["policy-audit", "stray"],
        "InputError: unexpected argument 'stray' for policy-audit",
    );
}

#[test]
fn policy_audit_warn_days_consumes_next_flag_as_its_value() {
    assert_input_error(
        &["policy-audit", "--warn-days", "--emit"],
        "InputError: invalid --warn-days value '--emit'; expected non-negative integer",
    );
}

#[test]
fn policy_audit_first_error_wins_over_later_invalid_value() {
    assert_input_error(
        &["policy-audit", "--bogus", "--warn-days", "x"],
        "InputError: unknown flag '--bogus'",
    );
}

#[test]
fn policy_audit_repeated_emit_uses_last_value() {
    let (code, stdout, stderr) = run(&["policy-audit", "--emit", "human", "--emit", "json"]);
    assert_eq!(code, 0, "stderr: {stderr}");
    let parsed: serde_json::Value = serde_json::from_str(&stdout).expect("policy-audit json");
    assert!(parsed.get("policy_digest").is_some(), "policy-audit json must carry policy_digest");
}
