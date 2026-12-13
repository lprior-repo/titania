use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use tempfile::{TempDir, tempdir};

const REJECT_REPORT: &str = r#"{"variant":"Reject","scope":"Edit","code_findings":[{"lane":"AstGrep","rule_id":"BYPASS_ALLOW_ATTR","effect":"Reject","location":{"Span":{"file":"src/a.rs","line_start":4,"col_start":0,"line_end":4,"col_end":10}},"message":"allow"}],"gate_failures":[],"per_lane":[]}"#;
const PASS_REPORT: &str =
    r#"{"variant":"Pass","scope":"Edit","code_findings":[],"gate_failures":[],"per_lane":[]}"#;
const EMPTY_REJECT: &str =
    r#"{"variant":"Reject","code_findings":[],"gate_failures":[],"per_lane":[]}"#;
const GATE_ONLY_REJECT: &str = r#"{"variant":"Reject","code_findings":[],"gate_failures":[{"InfraFailure":{"tool":"cargo","reason":"compile failed"}}],"per_lane":[]}"#;
const POLICY_ERROR: &str = r#"{"variant":"PolicyError","diagnostics":[{"message":"bad policy","file":null,"severity":"Error"}]}"#;
const INPUT_ERROR: &str = r#"{"variant":"InputError","diagnostics":[{"message":"bad input","tool":null,"severity":"Error"}]}"#;

const MALFORMED: [(&str, &str); 9] = [
    ("reject-bare", r#"{"variant":"Reject"}"#),
    ("reject-missing-gates", r#"{"variant":"Reject","code_findings":[],"per_lane":[]}"#),
    (
        "reject-null-findings",
        r#"{"variant":"Reject","code_findings":null,"gate_failures":"compile failed","per_lane":[]}"#,
    ),
    (
        "reject-string-findings",
        r#"{"variant":"Reject","code_findings":"x","gate_failures":[],"per_lane":[]}"#,
    ),
    (
        "reject-scalar-element",
        r#"{"variant":"Reject","code_findings":["x"],"gate_failures":[],"per_lane":[]}"#,
    ),
    ("pass-missing-per-lane", r#"{"variant":"Pass"}"#),
    ("pass-string-receipt", r#"{"variant":"Pass","per_lane":[],"receipt":"signed"}"#),
    ("policy-missing-diagnostics", r#"{"variant":"PolicyError"}"#),
    ("input-object-diagnostics", r#"{"variant":"InputError","diagnostics":{}}"#),
];

const INVALID_JSON: &str = r#"{"variant":"Reject","#;

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_titania-check"))
        .args(args)
        .output()
        .expect("run titania-check")
}

fn path_str(path: &Path) -> &str {
    path.to_str().expect("utf-8 path")
}

fn write_file(dir: &TempDir, name: &str, content: &str) -> PathBuf {
    let path = dir.path().join(name);
    fs::write(&path, content).expect("write file");
    path
}

fn describe(out: &Output) -> String {
    format!(
        "code: {:?}\nstdout: {}\nstderr: {}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn assert_not_a_report(out: &Output, bad: &Path, label: &str) {
    assert_eq!(out.status.code(), Some(3), "{label}: {}", describe(out));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("not a Titania report"), "{label}: {}", describe(out));
    assert!(stderr.contains(path_str(bad)), "{label}: stderr must name the file: {stderr}");
    assert!(out.stdout.is_empty(), "{label}: {}", describe(out));
}

fn report_commands(real: &Path, bad: &Path, base: &Path) -> Vec<(String, Vec<String>)> {
    let real = path_str(real).to_owned();
    let bad = path_str(bad).to_owned();
    let base = path_str(base).to_owned();
    let cmd = |parts: &[&str]| parts.iter().map(|part| (*part).to_owned()).collect::<Vec<_>>();
    vec![
        (String::from("diff current"), cmd(&["diff", &real, &bad, "--fail-on-regression"])),
        (String::from("diff baseline"), cmd(&["diff", &bad, &real])),
        (String::from("stats"), cmd(&["stats", &bad])),
        (String::from("filter"), cmd(&["filter", &bad, "--rule", "BYPASS"])),
        (String::from("merge"), cmd(&["merge", &real, &bad])),
        (String::from("trend"), cmd(&["trend", &real, &bad])),
        (String::from("baseline create"), cmd(&["baseline", "create", &bad])),
        (String::from("baseline check"), cmd(&["baseline", "check", &base, &bad, "--fail-on-new"])),
        (String::from("baseline ratchet"), cmd(&["baseline", "ratchet", &base, &bad])),
    ]
}

fn create_baseline(tmp: &TempDir, report: &Path) -> PathBuf {
    let base = tmp.path().join("baseline.json");
    let created = run(&["baseline", "create", path_str(report), "--out", path_str(&base)]);
    assert_eq!(created.status.code(), Some(0), "{}", describe(&created));
    base
}

fn run_args(args: &[String]) -> Output {
    let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
    run(&borrowed)
}

#[test]
fn every_report_command_rejects_missing_or_wrong_typed_fields() {
    let tmp = tempdir().expect("tempdir");
    let real = write_file(&tmp, "real.json", REJECT_REPORT);
    let base = create_baseline(&tmp, &real);
    MALFORMED.iter().for_each(|(name, content)| {
        let bad = write_file(&tmp, &format!("{name}.json"), content);
        report_commands(&real, &bad, &base).iter().for_each(|(label, args)| {
            assert_not_a_report(&run_args(args), &bad, &format!("{label} on {name}"));
        });
    });
}

#[test]
fn every_report_command_rejects_invalid_json_as_not_a_report() {
    let tmp = tempdir().expect("tempdir");
    let real = write_file(&tmp, "real.json", REJECT_REPORT);
    let base = create_baseline(&tmp, &real);
    let bad = write_file(&tmp, "truncated.json", INVALID_JSON);
    report_commands(&real, &bad, &base).iter().for_each(|(label, args)| {
        let out = run_args(args);
        assert_not_a_report(&out, &bad, label);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("failed to parse report JSON"), "{label}: {stderr}");
    });
}

#[test]
fn every_report_command_still_accepts_valid_reports_of_each_variant() {
    let tmp = tempdir().expect("tempdir");
    let real = write_file(&tmp, "real.json", REJECT_REPORT);
    let base = create_baseline(&tmp, &real);
    let valid =
        [PASS_REPORT, EMPTY_REJECT, GATE_ONLY_REJECT, POLICY_ERROR, INPUT_ERROR, REJECT_REPORT];
    valid.iter().enumerate().for_each(|(index, content)| {
        let good = write_file(&tmp, &format!("valid-{index}.json"), content);
        report_commands(&real, &good, &base).iter().for_each(|(label, args)| {
            let out = run_args(args);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(!stderr.contains("not a Titania report"), "{label} on valid-{index}: {stderr}");
            assert!(out.stderr.is_empty(), "{label} on valid-{index}: {}", describe(&out));
            assert_ne!(out.status.code(), Some(4), "{label} on valid-{index}: {}", describe(&out));
        });
    });
}

fn baseline_check_code(report: &str, fail_on_new: bool) -> Output {
    let tmp = tempdir().expect("tempdir");
    let path = write_file(&tmp, "report.json", report);
    let base_source = write_file(&tmp, "empty.json", EMPTY_REJECT);
    let base = create_baseline(&tmp, &base_source);
    let mut args = vec!["baseline", "check", path_str(&base), path_str(&path)];
    if fail_on_new {
        args.push("--fail-on-new");
    }
    run(&args)
}

#[test]
fn fail_on_new_exits_by_variant_when_no_finding_is_new() {
    let cases = [
        (PASS_REPORT, 0),
        (EMPTY_REJECT, 0),
        (GATE_ONLY_REJECT, 1),
        (POLICY_ERROR, 2),
        (INPUT_ERROR, 3),
        (REJECT_REPORT, 1),
    ];
    cases.iter().for_each(|(report, expected)| {
        let out = baseline_check_code(report, true);
        assert_eq!(out.status.code(), Some(*expected), "{report}: {}", describe(&out));
        assert!(!out.stdout.is_empty(), "{report}: {}", describe(&out));
    });
}

#[test]
fn baseline_check_without_fail_on_new_always_exits_zero() {
    [GATE_ONLY_REJECT, POLICY_ERROR, INPUT_ERROR, REJECT_REPORT].iter().for_each(|report| {
        let out = baseline_check_code(report, false);
        assert_eq!(out.status.code(), Some(0), "{report}: {}", describe(&out));
    });
}

#[test]
fn baseline_check_keeps_gate_only_reject_as_reject() {
    let out = baseline_check_code(GATE_ONLY_REJECT, true);
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(value["variant"].as_str(), Some("Reject"), "{}", describe(&out));
}

fn diff_output(baseline: &str, current: &str) -> Output {
    let tmp = tempdir().expect("tempdir");
    let base = write_file(&tmp, "base.json", baseline);
    let curr = write_file(&tmp, "curr.json", current);
    run(&["diff", path_str(&base), path_str(&curr), "--fail-on-regression", "--emit", "json"])
}

#[test]
fn diff_counts_a_worsened_variant_as_a_regression() {
    let worsened = [
        (REJECT_REPORT, POLICY_ERROR),
        (REJECT_REPORT, INPUT_ERROR),
        (PASS_REPORT, EMPTY_REJECT),
        (PASS_REPORT, POLICY_ERROR),
        (PASS_REPORT, INPUT_ERROR),
        (POLICY_ERROR, INPUT_ERROR),
    ];
    worsened.iter().for_each(|(baseline, current)| {
        let out = diff_output(baseline, current);
        assert_eq!(out.status.code(), Some(1), "{baseline} -> {current}: {}", describe(&out));
        let value: serde_json::Value = serde_json::from_slice(&out.stdout).expect("diff json");
        assert_eq!(value["regression"].as_bool(), Some(true), "{baseline} -> {current}");
    });
}

#[test]
fn diff_does_not_count_an_improved_or_equal_variant_as_a_regression() {
    let improved = [
        (POLICY_ERROR, EMPTY_REJECT),
        (INPUT_ERROR, POLICY_ERROR),
        (REJECT_REPORT, PASS_REPORT),
        (POLICY_ERROR, POLICY_ERROR),
        (PASS_REPORT, PASS_REPORT),
    ];
    improved.iter().for_each(|(baseline, current)| {
        let out = diff_output(baseline, current);
        assert_eq!(out.status.code(), Some(0), "{baseline} -> {current}: {}", describe(&out));
        let value: serde_json::Value = serde_json::from_slice(&out.stdout).expect("diff json");
        assert_eq!(value["regression"].as_bool(), Some(false), "{baseline} -> {current}");
    });
}
