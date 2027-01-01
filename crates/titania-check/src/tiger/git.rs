use super::{Change, LIMIT, Reports, needs_blobs, staged_change};
use std::{
    io::{BufRead as _, BufReader, Read as _, Write as _},
    process::{ChildStdin, ChildStdout, Command, Stdio},
};

struct Blobs {
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

fn git() -> Command {
    let mut command = Command::new("git");
    let _configured = command.env("GIT_NO_LAZY_FETCH", "1").args([
        "--no-replace-objects",
        "-c",
        "core.fsmonitor=false",
    ]);
    command
}

pub(super) fn staged(reports: &mut Reports) -> Result<(), String> {
    let changes = git()
        .args([
            "diff",
            "--cached",
            "--raw",
            "--no-abbrev",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "--no-relative",
            "--ignore-submodules=none",
            "-z",
            "--",
        ])
        .output()
        .map_err(|err| err.to_string())?;
    if !changes.status.success() {
        return Err(format!("git diff failed: {}", String::from_utf8_lossy(&changes.stderr)));
    }
    if changes.stdout.is_empty() {
        return Ok(());
    }
    let raw = std::str::from_utf8(&changes.stdout).map_err(|err| err.to_string())?;
    let mut child = git()
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|err| err.to_string())?;
    let input = child.stdin.take().ok_or("missing git input")?;
    let output = BufReader::new(child.stdout.take().ok_or("missing git output")?);
    let result = inspect(raw, Blobs { input, output }, reports);
    let status = child.wait().map_err(|err| err.to_string())?;
    result?;
    if status.success() { Ok(()) } else { Err(format!("git cat-file: {status}")) }
}

fn inspect(raw: &str, mut blobs: Blobs, reports: &mut Reports) -> Result<(), String> {
    let mut entries = raw.strip_suffix('\0').ok_or("unterminated git index diff")?.split('\0');
    while let Some(header) = entries.next() {
        let path = entries.next().ok_or("missing staged path")?;
        inspect_file(header, path, &mut blobs, reports)?;
    }
    Ok(())
}

fn inspect_file(
    header: &str,
    path: &str,
    blobs: &mut Blobs,
    reports: &mut Reports,
) -> Result<(), String> {
    let parts = header
        .strip_prefix(':')
        .ok_or("invalid git diff")?
        .split_ascii_whitespace()
        .collect::<Vec<_>>();
    let [old, new, base, index, status] = parts.as_slice() else {
        return Err(format!("invalid git header: {header}"));
    };
    if !matches!(*status, "A" | "D" | "M" | "T") {
        return Err(format!("{path}: unresolved index entry"));
    }
    let ids = Change {
        path,
        before: (*old != "000000").then_some(*base),
        after: (*new != "000000").then_some(*index),
    };
    if !needs_blobs(&ids, reports) {
        return Ok(());
    }
    if ![old, new].iter().all(|mode| matches!(**mode, "000000" | "100644" | "100755")) {
        return Err(format!("{path}: expected regular staged source"));
    }
    let before = read(blobs, base)?;
    let after = read(blobs, index)?;
    staged_change(&Change { path, before: before.as_deref(), after: after.as_deref() }, reports)
}

fn read(blobs: &mut Blobs, id: &str) -> Result<Option<String>, String> {
    if !matches!(id.len(), 40 | 64) || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(String::from("invalid git object id"));
    }
    if id.bytes().all(|b| b == b'0') {
        return Ok(None);
    }
    writeln!(blobs.input, "{id}").map_err(|err| err.to_string())?;
    let mut header = String::new();
    let _length = blobs.output.read_line(&mut header).map_err(|err| err.to_string())?;
    let prefix = format!("{id} blob ");
    let size = header
        .strip_prefix(&prefix)
        .ok_or_else(|| format!("missing git blob {id}"))?
        .trim_end()
        .parse::<usize>()
        .map_err(|err| err.to_string())?;
    if size > LIMIT {
        return Err(format!("blob {id} exceeds {LIMIT} bytes"));
    }
    let mut bytes = vec![0; size.saturating_add(1)];
    blobs.output.read_exact(&mut bytes).map_err(|err| err.to_string())?;
    if bytes.pop() != Some(b'\n') {
        return Err(String::from("invalid blob terminator"));
    }
    String::from_utf8(bytes).map(Some).map_err(|err| err.to_string())
}
