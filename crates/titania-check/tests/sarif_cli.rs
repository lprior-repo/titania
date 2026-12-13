use std::{
    env,
    path::Path,
    process::{Command, Stdio},
};

fn binary() -> std::path::PathBuf {
    env::var("CARGO_BIN_EXE_titania-check").expect("CARGO_BIN_EXE_titania-check not set").into()
}

fn run_in(cwd: &Path, args: &[&str]) -> (i32, String, String) {
    let mut cmd = Command::new(binary());
    let _ = cmd.current_dir(cwd);
    let _ = cmd.args(args);
    let _ = cmd.stdout(Stdio::piped());
    let _ = cmd.stderr(Stdio::piped());
    #[cfg(unix)]
    let _ = cmd.env("TITANIA_MOON_BIN", "/bin/true");
    let output = cmd.output().expect("spawn titania-check");
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn aggregate_emit_sarif_produces_valid_sarif_2_1_0() {
    let workspace = tempfile::tempdir().expect("tempdir");
    let (code, stdout, stderr) =
        run_in(workspace.path(), &["aggregate", "--scope", "edit", "--emit", "sarif"]);
    assert!(stderr.is_empty(), "unexpected stderr: {stderr}");
    assert_eq!(code, 1, "empty workspace must reject with exit 1");
    let parsed: serde_json::Value =
        serde_json::from_str(&stdout).expect("sarif stdout must parse as JSON");
    assert_eq!(parsed["$schema"], "https://json.schemastore.org/sarif-2.1.0.json");
    assert_eq!(parsed["version"], "2.1.0");
    assert_eq!(parsed["runs"][0]["tool"]["driver"]["name"], "titania");
    assert_eq!(parsed["runs"][0]["invocations"][0]["executionSuccessful"], false);
    assert!(
        !parsed["runs"][0]["results"].as_array().expect("results").is_empty(),
        "reject SARIF must include failure results"
    );
}

#[test]
fn aggregate_emit_sarif_with_out_writes_file() {
    let workspace = tempfile::tempdir().expect("tempdir");
    let out_path = workspace.path().join("report.sarif");
    let out_str = out_path.to_str().expect("utf8 path");
    let (code, stdout, stderr) = run_in(
        workspace.path(),
        &["aggregate", "--scope", "edit", "--emit", "sarif", "--out", out_str],
    );
    assert!(stderr.is_empty(), "unexpected stderr: {stderr}");
    assert!(stdout.is_empty(), "expected silent stdout when --out is used");
    assert_eq!(code, 1);
    let content = std::fs::read_to_string(&out_path).expect("read sarif file");
    let parsed: serde_json::Value = serde_json::from_str(&content).expect("valid sarif json");
    assert_eq!(parsed["version"], "2.1.0");
}
