#![deny(clippy::print_stdout)]
#![deny(clippy::print_stderr)]

use std::{
    io::Write,
    process::{Command, Stdio},
};

const UNKNOWN_SHA: &str = "unknown";
const MAX_SHA_LEN: usize = 64;
const BUILD_GIT_SHA_ENV: &str = "TITANIA_BUILD_GIT_SHA";
const WORKSPACE_NAME_ENV: &str = "TITANIA_WORKSPACE_NAME";

fn main() {
    emit_rerun_if_git_head_changed();
    let sha =
        resolve_git_sha().map_or_else(|_| String::from(UNKNOWN_SHA), |raw| sanitize_sha(&raw));
    emit_rustc_env(BUILD_GIT_SHA_ENV, &sha);
    emit_rustc_env(WORKSPACE_NAME_ENV, workspace_name_fallback());
}

fn emit_rerun_if_git_head_changed() {
    watch_git_path("HEAD");
    if let Ok(reference) = git_line(&["symbolic-ref", "--quiet", "HEAD"]) {
        watch_git_path(&reference);
        watch_git_path("packed-refs");
    }
}

fn watch_git_path(name: &str) {
    let Ok(path) = git_line(&["rev-parse", "--git-path", name]) else { return };
    if std::path::Path::new(&path).is_file() {
        let mut stdout = std::io::stdout().lock();
        match writeln!(stdout, "cargo:rerun-if-changed={path}") {
            Ok(()) | Err(_) => (),
        }
    }
}

enum ShaError {
    Git,
    Utf8,
    InvalidLine,
}

fn resolve_git_sha() -> Result<String, ShaError> {
    git_line(&["rev-parse", "--short", "HEAD"])
}

fn git_line(args: &[&str]) -> Result<String, ShaError> {
    let output = Command::new("git")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .map_err(|_io| ShaError::Git)?;
    if !output.status.success() {
        return Err(ShaError::Git);
    }
    let mut raw = String::from_utf8(output.stdout).map_err(|_utf8| ShaError::Utf8)?;
    raw.truncate(raw.trim_end().len());
    if raw.is_empty() || raw.contains(['\r', '\n']) {
        return Err(ShaError::InvalidLine);
    }
    Ok(raw)
}

fn sanitize_sha(raw: &str) -> String {
    let cleaned: String =
        raw.chars().filter(|c| c.is_ascii_hexdigit() || *c == '-').take(MAX_SHA_LEN).collect();
    if cleaned.is_empty() { String::from(UNKNOWN_SHA) } else { cleaned }
}

fn emit_rustc_env(key: &str, value: &str) {
    let mut stdout = std::io::stdout().lock();
    match writeln!(stdout, "cargo:rustc-env={key}={value}") {
        Ok(()) | Err(_) => (),
    }
}

const DEFAULT_WORKSPACE_NAME: &str = "titania";

#[must_use]
const fn workspace_name_fallback() -> &'static str {
    DEFAULT_WORKSPACE_NAME
}
