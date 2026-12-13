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
fn verify_receipt_cli_validates_pass_report_and_rejects_tampering() {
    let tmp = tempdir().expect("tempdir");
    write_clean_edit_workspace(tmp.path());
    let report_path = tmp.path().join("pass_report.json");

    let agg = titania_bin()
        .current_dir(tmp.path())
        .args([
            "aggregate",
            "--scope",
            "edit",
            "--emit",
            "json",
            "--out",
            report_path.to_str().expect("p"),
        ])
        .output()
        .expect("aggregate");
    assert!(agg.status.success(), "stderr: {}", String::from_utf8_lossy(&agg.stderr));

    let verify_ok = titania_bin()
        .args(["verify-receipt", report_path.to_str().expect("p"), "--emit", "json"])
        .output()
        .expect("verify ok");
    assert!(verify_ok.status.success(), "stderr: {}", String::from_utf8_lossy(&verify_ok.stderr));
    let val: serde_json::Value = serde_json::from_slice(&verify_ok.stdout).expect("parse verify");
    assert_eq!(val["valid"].as_bool(), Some(true));
    assert_eq!(val["lane_count"].as_u64(), Some(7));

    let wrong_pin = titania_bin()
        .args([
            "verify-receipt",
            report_path.to_str().expect("p"),
            "--expect-policy-digest",
            &"f".repeat(64),
            "--emit",
            "human",
        ])
        .output()
        .expect("verify wrong pin");
    assert_eq!(wrong_pin.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&wrong_pin.stdout).contains("INVALID"));
}

#[test]
fn trend_cli_emits_json_human_and_markdown_for_series() {
    let tmp = tempdir().expect("tempdir");
    let r1 = tmp.path().join("r1.json");
    let r2 = tmp.path().join("r2.json");
    let r3 = tmp.path().join("r3.json");

    let f_a = r#"{"lane":"AstGrep","rule_id":"BYPASS_ALLOW_ATTR","effect":"Reject","location":{"Span":{"file":"src/a.rs","line_start":4,"col_start":0,"line_end":4,"col_end":10}},"message":"allow"}"#;
    let f_b = r#"{"lane":"Clippy","rule_id":"CLIPPY_UNWRAP_USED","effect":"Reject","location":{"Span":{"file":"src/b.rs","line_start":9,"col_start":0,"line_end":9,"col_end":8}},"message":"unwrap"}"#;

    fs::write(
        &r1,
        format!(
            "{{\"variant\":\"Reject\",\"scope\":\"Edit\",\"code_findings\":[{f_a},{f_b}],\"gate_failures\":[],\"per_lane\":[]}}"
        ),
    )
    .expect("r1");
    fs::write(
        &r2,
        format!(
            "{{\"variant\":\"Reject\",\"scope\":\"Edit\",\"code_findings\":[{f_a}],\"gate_failures\":[],\"per_lane\":[]}}"
        ),
    )
    .expect("r2");
    fs::write(
        &r3,
        r#"{"variant":"Pass","scope":"Edit","code_findings":[],"gate_failures":[],"per_lane":[]}"#,
    )
    .expect("r3");

    let json_out = titania_bin()
        .args([
            "trend",
            r1.to_str().expect("r1"),
            r2.to_str().expect("r2"),
            r3.to_str().expect("r3"),
            "--emit",
            "json",
        ])
        .output()
        .expect("trend json");
    assert!(json_out.status.success(), "stderr: {}", String::from_utf8_lossy(&json_out.stderr));
    let parsed: serde_json::Value = serde_json::from_slice(&json_out.stdout).expect("parse trend");
    assert_eq!(parsed["snapshot_count"].as_u64(), Some(3));
    assert_eq!(parsed["net_delta"].as_i64(), Some(-2));
    assert_eq!(parsed["is_monotonically_improving"].as_bool(), Some(true));

    let md_out = titania_bin()
        .args(["trend", r1.to_str().expect("r1"), r3.to_str().expect("r3"), "--emit", "markdown"])
        .output()
        .expect("trend md");
    assert!(md_out.status.success());
    let md = String::from_utf8_lossy(&md_out.stdout);
    assert!(md.contains("## Titania Quality Trend"));
    assert!(md.contains("`r1.json`"));
}
