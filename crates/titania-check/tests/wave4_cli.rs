use std::{fs, path::Path, process::Command};

use tempfile::tempdir;

fn titania_bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_titania-check"))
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

#[test]
fn aggregate_emits_markdown_and_codeclimate() {
    let tmp = tempdir().expect("tempdir");
    write_clean_edit_workspace(tmp.path());

    let md_out = titania_bin()
        .current_dir(tmp.path())
        .args(["aggregate", "--scope", "edit", "--emit", "markdown"])
        .output()
        .expect("run markdown");
    assert!(md_out.status.success(), "stderr: {}", String::from_utf8_lossy(&md_out.stderr));
    let md = String::from_utf8_lossy(&md_out.stdout);
    assert!(md.contains("## Titania Quality Gate: Pass"));
    assert!(md.contains("### Lanes"));

    let cc_out = titania_bin()
        .current_dir(tmp.path())
        .args(["aggregate", "--scope", "edit", "--emit", "codeclimate"])
        .output()
        .expect("run codeclimate");
    assert!(cc_out.status.success(), "stderr: {}", String::from_utf8_lossy(&cc_out.stderr));
    let parsed: serde_json::Value = serde_json::from_slice(&cc_out.stdout).expect("valid json");
    assert_eq!(parsed.as_array().map(Vec::len), Some(0));
}

#[test]
fn diff_and_stats_cli_compare_and_summarize_reports() {
    let tmp = tempdir().expect("tempdir");
    let base_path = tmp.path().join("base.json");
    let curr_path = tmp.path().join("curr.json");

    let base_report =
        r#"{"variant":"Pass","scope":"Edit","code_findings":[],"gate_failures":[],"per_lane":[]}"#;
    let curr_report = r#"{"variant":"Reject","scope":"Edit","code_findings":[{"lane":"AstGrep","rule_id":"BYPASS_ALLOW_ATTR","effect":"Reject","location":{"Span":{"file":"src/lib.rs","line_start":10,"col_start":0,"line_end":10,"col_end":12}},"message":"disallowed allow"}],"gate_failures":[],"per_lane":[]}"#;
    fs::write(&base_path, base_report).expect("write base");
    fs::write(&curr_path, curr_report).expect("write curr");

    let diff_out = titania_bin()
        .args([
            "diff",
            base_path.to_str().expect("base"),
            curr_path.to_str().expect("curr"),
            "--emit",
            "json",
            "--fail-on-regression",
        ])
        .output()
        .expect("run diff");
    assert_eq!(diff_out.status.code(), Some(1));
    let diff_val: serde_json::Value = serde_json::from_slice(&diff_out.stdout).expect("diff json");
    assert_eq!(diff_val["regression"].as_bool(), Some(true));
    assert_eq!(diff_val["added_findings"].as_array().map(Vec::len), Some(1));

    let same_out = titania_bin()
        .args([
            "diff",
            curr_path.to_str().expect("curr"),
            curr_path.to_str().expect("curr"),
            "--emit",
            "markdown",
            "--fail-on-regression",
        ])
        .output()
        .expect("run same diff");
    assert!(same_out.status.success());
    assert!(String::from_utf8_lossy(&same_out.stdout).contains("No regressions"));

    let stats_out = titania_bin()
        .args(["stats", curr_path.to_str().expect("curr"), "--emit", "json"])
        .output()
        .expect("run stats");
    assert!(stats_out.status.success(), "stderr: {}", String::from_utf8_lossy(&stats_out.stderr));
    let stats_val: serde_json::Value =
        serde_json::from_slice(&stats_out.stdout).expect("stats json");
    assert_eq!(stats_val["total_findings"].as_u64(), Some(1));
    assert_eq!(stats_val["by_rule"]["BYPASS_ALLOW_ATTR"].as_u64(), Some(1));
}

#[test]
fn init_exception_generates_and_writes_auditable_exception() {
    let tmp = tempdir().expect("tempdir");
    let out = titania_bin()
        .current_dir(tmp.path())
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
        .expect("run init-exception");
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));

    let audit = titania_bin()
        .current_dir(tmp.path())
        .args(["policy-audit", "--emit", "json", "--warn-days", "45"])
        .output()
        .expect("run policy-audit");
    assert!(audit.status.success(), "stderr: {}", String::from_utf8_lossy(&audit.stderr));
    let val: serde_json::Value = serde_json::from_slice(&audit.stdout).expect("audit json");
    assert_eq!(val["active_exception_count"].as_u64(), Some(1));
    assert_eq!(val["expiring_soon"].as_array().map(Vec::len), Some(1));
}
