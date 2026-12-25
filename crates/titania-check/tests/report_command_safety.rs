#![cfg(unix)]

use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Command, Output},
};

use tempfile::tempdir;

const PASS: &str = r#"{"variant":"Pass","per_lane":[]}"#;
const LANES: [(&str, &str); 7] = [
    ("Fmt", "fmt"),
    ("Compile", "compile"),
    ("Clippy", "clippy"),
    ("AstGrep", "ast-grep"),
    ("Dylint", "dylint"),
    ("PanicScan", "panic-scan"),
    ("PolicyScan", "policy-scan"),
];

fn run_in(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_titania-check"))
        .current_dir(dir)
        .args(args)
        .output()
        .expect("run titania-check")
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn write_workspace(root: &Path) -> PathBuf {
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .expect("manifest");
    fs::create_dir_all(root.join("src")).expect("src dir");
    fs::write(root.join("src/lib.rs"), "pub fn ok() -> u32 { 1 }\n").expect("lib");
    let clean = root.join("clean");
    fs::create_dir_all(&clean).expect("clean dir");
    for (lane, stem) in LANES {
        let digest = "0".repeat(64);
        let artifact = format!(
            r#"{{"lane":"{lane}","outcome":{{"Clean":{{"evidence":{{"command":{{"executable":"titania-check","argv":["titania-check","run-lane","{stem}"]}},"tool_version":"test","exit_status":{{"Exited":{{"code":0}}}},"parsed_result_digest":"{digest}"}}}}}}}}"#
        );
        fs::write(clean.join(format!("{stem}.json")), artifact).expect("artifact");
    }
    clean
}

fn check_with_moon(script: &str) -> Output {
    let tmp = tempdir().expect("tempdir");
    let _clean = write_workspace(tmp.path());
    let stub = tmp.path().join("moon.sh");
    fs::write(&stub, format!("#!/bin/sh\nmkdir -p .titania/out/edit\n{script}\n")).expect("stub");
    fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).expect("chmod");
    Command::new(env!("CARGO_BIN_EXE_titania-check"))
        .current_dir(tmp.path())
        .args(["--scope", "edit"])
        .env("TITANIA_MOON_BIN", &stub)
        .output()
        .expect("run check")
}

#[test]
fn a_failed_moon_run_does_not_pass_on_clean_lane_output() {
    let copy = "cp clean/*.json .titania/out/edit/";
    let good = check_with_moon(copy);
    assert_eq!(good.status.code(), Some(0), "{}", stderr(&good));

    let bad = check_with_moon(&format!("{copy}\ncase \"$2\" in *policy-scan) exit 1;; esac"));
    assert_eq!(bad.status.code(), Some(1), "{}", stderr(&bad));
    let report: serde_json::Value = serde_json::from_slice(&bad.stdout).expect("report");
    let failures = report["gate_failures"].as_array().expect("gate failures");
    assert_eq!(failures.len(), 1, "{report}");
    let reason = failures[0]["InfraFailure"]["reason"].as_str().expect("reason");
    assert!(
        reason.starts_with("moon run :titania-policy-scan failed (exit status: 1)"),
        "{reason}"
    );
}

#[test]
fn a_moon_run_that_fails_for_an_informational_finding_still_passes() {
    let note = r#"{"lane":"AstGrep","outcome":{"Findings":[{"lane":"AstGrep","rule_id":"FUNC_WILDCARD_IMPORT","location":"Workspace","message":"note","repair":"None","effect":"Informational"}]}}"#;
    let script = format!(
        "cp clean/*.json .titania/out/edit/\nprintf '%s' '{note}' > .titania/out/edit/ast-grep.json\ncase \"$2\" in *ast-grep) exit 1;; esac"
    );
    let out = check_with_moon(&script);
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{text}{}", stderr(&out));
}

#[test]
fn verify_receipt_refuses_a_stripped_pass_report() {
    let tmp = tempdir().expect("tempdir");
    let clean = write_workspace(tmp.path());
    let out_dir = tmp.path().join(".titania/out");
    fs::create_dir_all(&out_dir).expect("out dir");
    fs::rename(&clean, out_dir.join("edit")).expect("artifacts");
    let args = ["aggregate", "--scope", "edit", "--out", "pass.json"];
    assert_eq!(run_in(tmp.path(), &args).status.code(), Some(0));
    assert_eq!(run_in(tmp.path(), &["verify-receipt", "pass.json"]).status.code(), Some(0));

    let text = fs::read_to_string(tmp.path().join("pass.json")).expect("report");
    let mut report: serde_json::Value = serde_json::from_str(&text).expect("json");
    let _lanes = report.as_object_mut().expect("object").remove("per_lane").expect("per_lane");
    fs::write(tmp.path().join("stripped.json"), report.to_string()).expect("stripped");
    let out = run_in(tmp.path(), &["verify-receipt", "stripped.json"]);
    assert_eq!(out.status.code(), Some(1));
    let shown = String::from_utf8_lossy(&out.stdout);
    assert!(shown.contains("Pass report is missing `per_lane`"), "{shown}");
}

#[test]
fn a_flag_is_not_taken_as_the_value_of_another_flag() {
    let tmp = tempdir().expect("tempdir");
    fs::write(tmp.path().join("r.json"), PASS).expect("report");
    let cases: [(&[&str], &str); 7] = [
        (&["aggregate", "--scope", "edit", "--out", "--emit"], "--out"),
        (&["merge", "r.json", "--out", "--emit"], "--out"),
        (&["filter", "r.json", "--out", ""], "--out"),
        (&["filter", "r.json", "--rule", "--lane"], "--rule"),
        (&["baseline", "create", "r.json", "--out", "--help"], "--out"),
        (&["init-exception", "--reason", "--write"], "--reason"),
        (
            &["verify-receipt", "r.json", "--expect-policy-digest", "--emit"],
            "--expect-policy-digest",
        ),
    ];
    for (args, flag) in cases {
        let out = run_in(tmp.path(), args);
        assert_eq!(out.status.code(), Some(3), "{args:?}");
        assert_eq!(stderr(&out), format!("InputError: missing value for {flag}\n"), "{args:?}");
    }
    assert_eq!(fs::read_dir(tmp.path()).expect("dir").count(), 1, "nothing may be written");
}

#[test]
fn a_repeated_pin_filter_or_exception_field_is_refused() {
    let tmp = tempdir().expect("tempdir");
    fs::write(tmp.path().join("r.json"), PASS).expect("report");
    let cases: [(&[&str], &str, &str); 3] = [
        (
            &[
                "verify-receipt",
                "r.json",
                "--expect-source-digest",
                "a",
                "--expect-source-digest",
                "b",
            ],
            "--expect-source-digest",
            "verify-receipt",
        ),
        (&["filter", "r.json", "--rule", "A", "--rule", "B"], "--rule", "filter"),
        (&["init-exception", "--path", "a", "--path", "b"], "--path", "init-exception"),
    ];
    for (args, flag, command) in cases {
        let out = run_in(tmp.path(), args);
        assert_eq!(out.status.code(), Some(3), "{args:?}");
        let expected = format!("InputError: unexpected argument '{flag}' for {command}\n");
        assert_eq!(stderr(&out), expected, "{args:?}");
    }
}

#[test]
fn report_commands_do_not_write_through_a_link() {
    let tmp = tempdir().expect("tempdir");
    let private = tmp.path().join("private");
    fs::write(&private, "keep").expect("private");
    fs::write(tmp.path().join("r.json"), PASS).expect("report");
    symlink(&private, tmp.path().join("out.json")).expect("link");
    let commands: [&[&str]; 3] = [
        &["merge", "r.json", "--out", "out.json"],
        &["filter", "r.json", "--out", "out.json"],
        &["baseline", "create", "r.json", "--out", "out.json"],
    ];
    for args in commands {
        let out = run_in(tmp.path(), args);
        assert_eq!(out.status.code(), Some(4), "{args:?}");
        assert!(stderr(&out).contains("symbolic link"), "{args:?}: {}", stderr(&out));
    }
    assert_eq!(fs::read_to_string(&private).expect("private"), "keep");
    let in_place = run_in(tmp.path(), &["filter", "r.json", "--out", "r.json"]);
    assert_eq!(in_place.status.code(), Some(0), "{}", stderr(&in_place));
}

fn make_pipe(path: &Path) {
    let made = Command::new("mkfifo").arg(path).status().expect("mkfifo");
    assert!(made.success());
}

#[test]
fn a_pipe_in_place_of_a_profile_file_does_not_hang() {
    let tmp = tempdir().expect("tempdir");
    let profile = tmp.path().join(".titania/profiles/strict-ai");
    fs::create_dir_all(&profile).expect("profile");
    make_pipe(&profile.join("exceptions.toml"));
    let commands: [&[&str]; 3] = [
        &["policy-audit"],
        &["prune-exceptions"],
        &[
            "init-exception",
            "--rule",
            "BYPASS_ALLOW_ATTR",
            "--path",
            "src/lib.rs",
            "--owner",
            "a",
            "--reason",
            "b",
            "--review",
            "c",
            "--write",
        ],
    ];
    for args in commands {
        let out = run_in(tmp.path(), args);
        assert_eq!(out.status.code(), Some(4), "{args:?}");
        assert!(stderr(&out).contains("not a regular file"), "{args:?}: {}", stderr(&out));
    }
}

#[test]
fn exceptions_are_not_written_outside_the_workspace() {
    let tmp = tempdir().expect("tempdir");
    let root = tmp.path().join("root");
    let outside = tmp.path().join("outside");
    fs::create_dir_all(&root).expect("root");
    fs::create_dir_all(outside.join("profiles/strict-ai")).expect("outside");
    let expired = "[[exceptions]]\nrule_id = \"BYPASS_UNSAFE_CODE\"\npath = \"src/old.rs\"\nowner = \"bob\"\nreason = \"old\"\nreview = \"PR-2\"\nexpires_on = \"2020-01-01\"\n";
    let file = outside.join("profiles/strict-ai/exceptions.toml");
    fs::write(&file, expired).expect("exceptions");
    symlink(&outside, root.join(".titania")).expect("link");
    let out = run_in(&root, &["prune-exceptions", "--write"]);
    assert_eq!(out.status.code(), Some(4), "{}", stderr(&out));
    assert!(stderr(&out).contains("leaves the workspace"), "{}", stderr(&out));
    assert_eq!(fs::read_to_string(&file).expect("exceptions"), expired);
}
