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

fn compile(dir: &Path) -> std::io::Result<std::path::PathBuf> {
    let tool = dir.join("comment-free");
    let status = Command::new("rustc")
        .current_dir(root())
        .args(["--edition=2024", "scripts/dev/comment_free.rs", "-o"])
        .arg(&tool)
        .status()?;
    assert!(status.success());
    Ok(tool)
}

fn comment_free(tool: &Path, mode: &str, target: &Path) -> std::io::Result<Option<i32>> {
    let output = Command::new(tool).current_dir(root()).arg(mode).arg(target).output()?;
    assert!(output.stderr.is_empty(), "{:?}", output.stderr);
    Ok(output.status.code())
}

#[test]
fn here_document_bodies_are_kept_and_real_comments_are_removed() -> std::io::Result<()> {
    let tmp = tempdir()?;
    let tool = compile(tmp.path())?;
    let path = tmp.path().join("sample.sh");
    fs::write(&path, SCRIPT)?;
    assert_eq!(comment_free(&tool, "--check", &path)?, Some(0));
    fs::write(&path, format!("{SCRIPT}# note\necho ok # note\n"))?;
    assert_eq!(comment_free(&tool, "--check", &path)?, Some(1));
    assert_eq!(comment_free(&tool, "--write", &path)?, Some(0));
    let after = fs::read_to_string(&path)?;
    assert_eq!(after, format!("{SCRIPT}echo ok\n"));
    tmp.close()
}

#[test]
fn the_exempt_fixture_is_exempt_by_its_absolute_path_too() -> std::io::Result<()> {
    let tmp = tempdir()?;
    let tool = compile(tmp.path())?;
    let fixture = "crates/titania-lanes/tests/fixtures/ast_grep/bypass/bypass_inline_suppression_violation.rs";
    assert_eq!(comment_free(&tool, "--check", Path::new(fixture))?, Some(0));
    let absolute = root().canonicalize()?.join(fixture);
    assert_eq!(comment_free(&tool, "--check", &absolute)?, Some(0));
    tmp.close()
}
