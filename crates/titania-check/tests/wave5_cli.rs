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
fn aggregate_emits_checkstyle_and_csv() {
    let tmp = tempdir().expect("tempdir");
    write_clean_edit_workspace(tmp.path());

    let xml_out = titania_bin()
        .current_dir(tmp.path())
        .args(["aggregate", "--scope", "edit", "--emit", "checkstyle"])
        .output()
        .expect("run checkstyle");
    assert!(xml_out.status.success(), "stderr: {}", String::from_utf8_lossy(&xml_out.stderr));
    let xml = String::from_utf8_lossy(&xml_out.stdout);
    assert!(xml.contains("<checkstyle version=\"8.0\">"));

    let csv_out = titania_bin()
        .current_dir(tmp.path())
        .args(["aggregate", "--scope", "edit", "--emit", "csv"])
        .output()
        .expect("run csv");
    assert!(csv_out.status.success(), "stderr: {}", String::from_utf8_lossy(&csv_out.stderr));
    let csv = String::from_utf8_lossy(&csv_out.stdout);
    assert!(csv.starts_with("kind,lane,rule_id,effect,file,line,col,message\n"));
}

#[test]
fn filter_and_merge_cli_work_end_to_end() {
    let tmp = tempdir().expect("tempdir");
    let r1 = tmp.path().join("r1.json");
    let r2 = tmp.path().join("r2.json");

    let j1 = r#"{"variant":"Reject","scope":"Edit","code_findings":[{"lane":"AstGrep","rule_id":"BYPASS_ALLOW_ATTR","effect":"Reject","location":{"Span":{"file":"src/a.rs","line_start":4,"col_start":0,"line_end":4,"col_end":10}},"message":"allow"},{"lane":"Clippy","rule_id":"CLIPPY_UNWRAP_USED","effect":"Reject","location":{"Span":{"file":"src/b.rs","line_start":9,"col_start":0,"line_end":9,"col_end":8}},"message":"unwrap"}],"gate_failures":[],"per_lane":[]}"#;
    let j2 =
        r#"{"variant":"Pass","scope":"Edit","code_findings":[],"gate_failures":[],"per_lane":[]}"#;
    fs::write(&r1, j1).expect("r1");
    fs::write(&r2, j2).expect("r2");

    let filt_out = titania_bin()
        .args(["filter", r1.to_str().expect("r1"), "--rule", "BYPASS", "--emit", "csv"])
        .output()
        .expect("run filter");
    assert!(filt_out.status.success(), "stderr: {}", String::from_utf8_lossy(&filt_out.stderr));
    let csv = String::from_utf8_lossy(&filt_out.stdout);
    assert_eq!(csv.lines().count(), 2);
    assert!(csv.contains("BYPASS_ALLOW_ATTR"));

    let merge_out = titania_bin()
        .args(["merge", r1.to_str().expect("r1"), r2.to_str().expect("r2"), "--emit", "json"])
        .output()
        .expect("run merge");
    assert!(merge_out.status.success(), "stderr: {}", String::from_utf8_lossy(&merge_out.stderr));
    let merged: serde_json::Value = serde_json::from_slice(&merge_out.stdout).expect("merged json");
    assert_eq!(merged["variant"].as_str(), Some("Reject"));
    assert_eq!(merged["merged_report_count"].as_u64(), Some(2));
    assert_eq!(merged["code_findings"].as_array().map(Vec::len), Some(2));
}

#[test]
fn prune_exceptions_cli_removes_only_expired_and_writes_clean_file() {
    let tmp = tempdir().expect("tempdir");
    let profile_dir = tmp.path().join(".titania/profiles/strict-ai");
    fs::create_dir_all(&profile_dir).expect("dir");
    let exc_file = profile_dir.join("exceptions.toml");
    fs::write(
        &exc_file,
        "[[exceptions]]\nrule_id = \"BYPASS_ALLOW_ATTR\"\npath = \"src/lib.rs\"\nowner = \"alice\"\nreason = \"active\"\nreview = \"PR-1\"\nexpires_on = \"2099-12-31\"\n\n[[exceptions]]\nrule_id = \"BYPASS_UNSAFE_CODE\"\npath = \"src/old.rs\"\nowner = \"bob\"\nreason = \"old\"\nreview = \"PR-2\"\nexpires_on = \"2020-01-01\"\n",
    )
    .expect("write exceptions");

    let prune_out = titania_bin()
        .current_dir(tmp.path())
        .args(["prune-exceptions", "--emit", "json", "--write"])
        .output()
        .expect("run prune");
    assert!(prune_out.status.success(), "stderr: {}", String::from_utf8_lossy(&prune_out.stderr));
    let val: serde_json::Value = serde_json::from_slice(&prune_out.stdout).expect("prune json");
    assert_eq!(val["kept_count"].as_u64(), Some(1));
    assert_eq!(val["removed_count"].as_u64(), Some(1));

    let audit_out = titania_bin()
        .current_dir(tmp.path())
        .args(["policy-audit", "--emit", "json"])
        .output()
        .expect("run audit after prune");
    assert!(audit_out.status.success(), "stderr: {}", String::from_utf8_lossy(&audit_out.stderr));
}
