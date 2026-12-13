use std::{fs, path::PathBuf, process::Command};

use tempfile::tempdir;

fn titania_bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_titania-check"))
}

fn write_pass_edit_artifacts(root: &std::path::Path) {
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .expect("manifest");
    fs::create_dir_all(root.join("src")).expect("src dir");
    fs::write(root.join("src/lib.rs"), "pub fn ok() -> u32 { 1 }\n").expect("lib");
    let dir = root.join(".titania/out/edit");
    fs::create_dir_all(&dir).expect("create outputs dir");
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
        let payload = format!(
            r#"{{"lane":"{lane}","outcome":{{"Clean":{{"evidence":{{"command":{{"executable":"titania-check","argv":["titania-check","run-lane","{stem}"]}},"tool_version":"embedded-test","exit_status":{{"Exited":{{"code":0}}}},"parsed_result_digest":"0000000000000000000000000000000000000000000000000000000000000000"}}}}}}}}"#,
        );
        fs::write(dir.join(format!("{stem}.json")), payload).expect("write lane");
    }
}

#[test]
fn aggregate_emits_self_contained_html() {
    let tmp = tempdir().expect("tempdir");
    write_pass_edit_artifacts(tmp.path());

    let out = titania_bin()
        .current_dir(tmp.path())
        .args(["aggregate", "--scope", "edit", "--emit", "html"])
        .output()
        .expect("run aggregate html");
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let html = String::from_utf8_lossy(&out.stdout);
    assert!(html.starts_with("<!DOCTYPE html>"));
    assert!(html.contains("Titania Quality Gate Report"));
    assert!(html.contains("Pass"));
}

#[test]
fn baseline_create_check_and_ratchet_cli_end_to_end() {
    let tmp = tempdir().expect("tempdir");
    let r1: PathBuf = tmp.path().join("r1.json");
    let r2: PathBuf = tmp.path().join("r2.json");
    let r3: PathBuf = tmp.path().join("r3.json");
    let base: PathBuf = tmp.path().join("baseline.json");
    let ratcheted: PathBuf = tmp.path().join("ratcheted.json");

    let f_a = r#"{"lane":"AstGrep","rule_id":"BYPASS_ALLOW_ATTR","effect":"Reject","location":{"Span":{"file":"src/a.rs","line_start":4,"col_start":0,"line_end":4,"col_end":10}},"message":"allow"}"#;
    let f_b = r#"{"lane":"Clippy","rule_id":"CLIPPY_UNWRAP_USED","effect":"Reject","location":{"Span":{"file":"src/b.rs","line_start":9,"col_start":0,"line_end":9,"col_end":8}},"message":"unwrap"}"#;
    let f_c = r#"{"lane":"PanicScan","rule_id":"PANIC_EXPLICIT","effect":"Reject","location":{"Span":{"file":"src/c.rs","line_start":12,"col_start":0,"line_end":12,"col_end":6}},"message":"panic"}"#;

    fs::write(
        &r1,
        format!(
            "{{\"variant\":\"Reject\",\"scope\":\"Edit\",\"code_findings\":[{f_a},{f_b}],\"gate_failures\":[],\"per_lane\":[]}}"
        ),
    )
    .expect("write r1");
    fs::write(
        &r2,
        format!(
            "{{\"variant\":\"Reject\",\"scope\":\"Edit\",\"code_findings\":[{f_a},{f_c}],\"gate_failures\":[],\"per_lane\":[]}}"
        ),
    )
    .expect("write r2");
    fs::write(
        &r3,
        format!(
            "{{\"variant\":\"Reject\",\"scope\":\"Edit\",\"code_findings\":[{f_a}],\"gate_failures\":[],\"per_lane\":[]}}"
        ),
    )
    .expect("write r3");

    let create_out = titania_bin()
        .args([
            "baseline",
            "create",
            r1.to_str().expect("r1"),
            "--out",
            base.to_str().expect("base"),
        ])
        .output()
        .expect("baseline create");
    assert!(create_out.status.success(), "stderr: {}", String::from_utf8_lossy(&create_out.stderr));

    let same_check = titania_bin()
        .args([
            "baseline",
            "check",
            base.to_str().expect("base"),
            r1.to_str().expect("r1"),
            "--fail-on-new",
        ])
        .output()
        .expect("baseline check same");
    assert!(same_check.status.success());
    let same_json: serde_json::Value =
        serde_json::from_slice(&same_check.stdout).expect("parse same check");
    assert_eq!(same_json["variant"].as_str(), Some("Pass"));
    assert_eq!(same_json["baseline_summary"]["new_count"].as_u64(), Some(0));

    let new_check = titania_bin()
        .args([
            "baseline",
            "check",
            base.to_str().expect("base"),
            r2.to_str().expect("r2"),
            "--fail-on-new",
        ])
        .output()
        .expect("baseline check new");
    assert_eq!(new_check.status.code(), Some(1));
    let new_json: serde_json::Value =
        serde_json::from_slice(&new_check.stdout).expect("parse new check");
    assert_eq!(new_json["baseline_summary"]["new_count"].as_u64(), Some(1));
    assert_eq!(new_json["baseline_summary"]["stale_count"].as_u64(), Some(1));

    let ratchet_out = titania_bin()
        .args([
            "baseline",
            "ratchet",
            base.to_str().expect("base"),
            r3.to_str().expect("r3"),
            "--out",
            ratcheted.to_str().expect("ratcheted"),
        ])
        .output()
        .expect("baseline ratchet");
    assert!(ratchet_out.status.success());
    let ratcheted_val: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&ratcheted).expect("read ratcheted"))
            .expect("parse ratcheted");
    assert_eq!(ratcheted_val["total"].as_u64(), Some(1));

    let tampered = tmp.path().join("tampered.json");
    let mut bad_val = ratcheted_val;
    bad_val["digest"] = serde_json::Value::String("f".repeat(64));
    fs::write(&tampered, serde_json::to_string(&bad_val).expect("ser")).expect("write tampered");
    let bad_check = titania_bin()
        .args(["baseline", "check", tampered.to_str().expect("tampered"), r3.to_str().expect("r3")])
        .output()
        .expect("baseline check tampered");
    assert_eq!(bad_check.status.code(), Some(3));
}
