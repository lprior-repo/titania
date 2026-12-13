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
fn list_rules_emits_filtered_json_and_human() {
    let out = titania_bin()
        .args(["list-rules", "--prefix", "BYPASS", "--emit", "json"])
        .output()
        .expect("run list-rules");
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let val: serde_json::Value = serde_json::from_slice(&out.stdout).expect("valid json");
    let rules = val["rules"].as_array().expect("rules array");
    assert!(!rules.is_empty());
    assert!(rules.iter().all(|r| r["rule_id"].as_str().is_some_and(|id| id.starts_with("BYPASS"))));
}

#[test]
fn policy_audit_reports_valid_policy_and_rejects_expired() {
    let tmp = tempdir().expect("tempdir");
    let profile_dir = tmp.path().join(".titania/profiles/strict-ai");
    fs::create_dir_all(&profile_dir).expect("profile dir");
    fs::write(
        profile_dir.join("exceptions.toml"),
        "[[exceptions]]\nrule_id = \"BYPASS_ALLOW_ATTR\"\npath = \"src/lib.rs\"\nowner = \"alice\"\nreason = \"temp\"\nreview = \"PR-1\"\nexpires_on = \"2099-12-31\"\n",
    )
    .expect("exceptions");

    let ok_out = titania_bin()
        .current_dir(tmp.path())
        .args(["policy-audit", "--emit", "json", "--warn-days", "30"])
        .output()
        .expect("run policy-audit");
    assert!(ok_out.status.success(), "stderr: {}", String::from_utf8_lossy(&ok_out.stderr));
    let report: serde_json::Value = serde_json::from_slice(&ok_out.stdout).expect("json");
    assert_eq!(report["active_exception_count"].as_u64(), Some(1));
    assert_eq!(report["expiring_soon"].as_array().map(Vec::len), Some(0));

    fs::write(
        profile_dir.join("exceptions.toml"),
        "[[exceptions]]\nrule_id = \"BYPASS_ALLOW_ATTR\"\npath = \"src/lib.rs\"\nowner = \"alice\"\nreason = \"old\"\nreview = \"PR-1\"\nexpires_on = \"2020-01-01\"\n",
    )
    .expect("expired");
    let expired_out = titania_bin()
        .current_dir(tmp.path())
        .args(["policy-audit", "--emit", "json"])
        .output()
        .expect("run expired policy-audit");
    assert_eq!(expired_out.status.code(), Some(2));
}

#[test]
fn aggregate_emits_github_and_junit_to_stdout_and_file() {
    let tmp = tempdir().expect("tempdir");
    write_clean_edit_workspace(tmp.path());

    let gh_out = titania_bin()
        .current_dir(tmp.path())
        .args(["aggregate", "--scope", "edit", "--emit", "github"])
        .output()
        .expect("run aggregate github");
    assert!(gh_out.status.success(), "stderr: {}", String::from_utf8_lossy(&gh_out.stderr));
    assert!(String::from_utf8_lossy(&gh_out.stdout).trim().is_empty());

    let junit_path = tmp.path().join("report.xml");
    let junit_out = titania_bin()
        .current_dir(tmp.path())
        .args([
            "aggregate",
            "--scope",
            "edit",
            "--emit",
            "junit",
            "--out",
            junit_path.to_str().expect("path"),
        ])
        .output()
        .expect("run aggregate junit");
    assert!(junit_out.status.success(), "stderr: {}", String::from_utf8_lossy(&junit_out.stderr));
    let xml = fs::read_to_string(&junit_path).expect("read junit xml");
    assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>"));
    assert!(xml.contains("<testsuite name=\"titania\""));
    assert!(xml.contains("failures=\"0\" errors=\"0\""));
}

fn list_rule_ids(args: &[&str]) -> Vec<String> {
    let out = titania_bin().args(args).output().expect("run list-rules");
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let val: serde_json::Value = serde_json::from_slice(&out.stdout).expect("valid json");
    val["rules"]
        .as_array()
        .expect("rules array")
        .iter()
        .filter_map(|rule| rule["rule_id"].as_str().map(str::to_owned))
        .collect()
}

#[test]
fn list_rules_source_filter_includes_rules_enforced_by_several_sources() {
    let dylint = list_rule_ids(&["list-rules", "--source", "dylint", "--emit", "json"]);
    let ast_grep = list_rule_ids(&["list-rules", "--source", "AST-GREP", "--emit", "json"]);
    let combined = list_rule_ids(&["list-rules", "--source", "ast-grep+dylint", "--emit", "json"]);

    assert!(dylint.iter().any(|id| id == "BOUNDED_EXECUTION_UNBOUNDED_LOOP"), "{dylint:?}");
    assert!(dylint.iter().any(|id| id == "FUNC_UNWRAP_USED"), "{dylint:?}");
    assert!(ast_grep.iter().any(|id| id == "BOUNDED_EXECUTION_UNBOUNDED_LOOP"), "{ast_grep:?}");
    assert!(!ast_grep.iter().any(|id| id == "FUNC_UNWRAP_USED"), "{ast_grep:?}");
    assert!(combined.iter().any(|id| id == "BOUNDED_EXECUTION_UNBOUNDED_LOOP"), "{combined:?}");
    assert!(!combined.iter().any(|id| id == "FUNC_UNWRAP_USED"), "{combined:?}");
    assert!(list_rule_ids(&["list-rules", "--source", "grep", "--emit", "json"]).is_empty());
}
