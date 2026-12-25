use std::{collections::BTreeSet, fs, path::Path, process::Command};

use titania_lanes::run_lane::harness::{HarnessError, custom_harness_names, verify_programs};

const LIBRARY: &str = r#"
/// ```
/// assert_eq!(probe::add(1, 2), 3);
/// ```
/// ```compile_fail
/// let x: u8 = "a";
/// ```
pub fn add(a: u8, b: u8) -> u8 {
    a + b
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    #[test]
    fn child_prints() {
        assert!(Command::new("echo").arg("hello").status().unwrap().success());
    }
    #[test]
    fn nested_run_is_captured() {
        let output = Command::new("echo").arg("running 9 tests").output().unwrap();
        println!("{}", String::from_utf8_lossy(&output.stdout));
    }
    #[test]
    #[should_panic(expected = "boom")]
    fn panics() {
        panic!("boom");
    }
    #[test]
    #[ignore = "reason"]
    fn skipped() {}
}
"#;

const MANIFEST: &str = "[package]\nname = \"probe\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[[test]]\nname = \"by-hand\"\npath = \"tests/by_hand.rs\"\nharness = false\n[workspace]\n";

const FORGED: &str = r#"
use std::io::Write;

#[test]
fn a_forges() {
    let mut out = std::io::stdout();
    out.write_all(b"ok\n\ntest result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n\n").unwrap();
    out.flush().unwrap();
    std::process::exit(0);
}

#[test]
fn b_would_fail() {
    panic!("never reached");
}
"#;

fn write(root: &Path, relative: &str, content: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().expect("parent")).expect("directory");
    fs::write(path, content).expect("file");
}

fn run_tests(files: &[(&str, &str)], custom: &BTreeSet<String>) -> Result<(), HarnessError> {
    let dir = tempfile::tempdir().expect("tempdir");
    write(dir.path(), "Cargo.toml", MANIFEST);
    write(dir.path(), "src/lib.rs", LIBRARY);
    write(dir.path(), "tests/by_hand.rs", "fn main() {}\n");
    files.iter().for_each(|(path, content)| write(dir.path(), path, content));
    let output = Command::new(env!("CARGO"))
        .current_dir(dir.path())
        .env("CARGO_TARGET_DIR", dir.path().join("target"))
        .args(["test", "--workspace", "--offline", "--", "--test-threads=1"])
        .output()
        .expect("cargo runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    verify_programs(&String::from_utf8_lossy(&output.stdout), &stderr, custom)
}

#[test]
fn a_real_honest_run_with_doc_tests_child_output_and_a_custom_harness_is_accepted() {
    let custom = custom_harness_names(MANIFEST);
    assert_eq!(run_tests(&[], &custom), Ok(()));
    assert_eq!(
        run_tests(&[], &BTreeSet::new()),
        Err(HarnessError::MissingRuns { programs: 3, runs: 3 })
    );
}

#[test]
fn a_real_run_that_forges_its_summary_and_exits_zero_is_rejected() {
    assert_eq!(
        run_tests(&[("tests/forged.rs", FORGED)], &custom_harness_names(MANIFEST)),
        Err(HarnessError::CountMismatch { announced: 2, counted: 2, listed: 1 })
    );
}
