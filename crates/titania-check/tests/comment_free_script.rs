use std::{fs, path::Path, process::Command};

use tempfile::tempdir;

const SCRIPT: &str = concat!(
    "python3 - << EOF\n# body one\nEOF\n",
    "cat <<\\END; echo x\n# body two\nEND\n",
    "total=\"$(python3 - \"${A}\" <<'END-3'\n# body three\nEND-3\n)\"\n",
    "cat <<- \"A B\"\n\t# body four\n\tA B\n",
    "cat <<< word\necho $((1 << SHIFT))\nif ((a << b)); then :; fi\n",
);

fn root() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

fn comment_free(mode: &str, target: &Path) -> Option<i32> {
    Command::new("python3")
        .current_dir(root())
        .args(["scripts/dev/comment_free.py", mode])
        .arg(target)
        .output()
        .expect("run comment_free.py")
        .status
        .code()
}

#[test]
fn here_document_bodies_are_kept_and_real_comments_are_removed() {
    let tmp = tempdir().expect("tempdir");
    let path = tmp.path().join("sample.sh");
    fs::write(&path, SCRIPT).expect("sample");
    assert_eq!(comment_free("--check", &path), Some(0));
    fs::write(&path, format!("{SCRIPT}# note\necho ok # note\n")).expect("sample");
    assert_eq!(comment_free("--check", &path), Some(1));
    assert_eq!(comment_free("--write", &path), Some(0));
    let after = fs::read_to_string(&path).expect("sample");
    assert_eq!(after, format!("{SCRIPT}echo ok\n"));
}

#[test]
fn the_exempt_fixture_is_exempt_by_its_absolute_path_too() {
    let fixture = "crates/titania-lanes/tests/fixtures/ast_grep/bypass/bypass_inline_suppression_violation.rs";
    assert_eq!(comment_free("--check", Path::new(fixture)), Some(0));
    let absolute = root().canonicalize().expect("root").join(fixture);
    assert_eq!(comment_free("--check", &absolute), Some(0));
}
