use std::{
    ops::ControlFlow,
    path::{Path, PathBuf},
};

use crate::{OutputComponent, OutputError};
use titania_core::GateScope;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoctorStatus {
    Ok,
    MissingRequiredTools,
}

impl DoctorStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "OK",
            Self::MissingRequiredTools => "MissingRequiredTools",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolRow {
    pub name: &'static str,
    pub required: bool,
    pub installed: bool,
    pub version: Option<String>,
    pub path: Option<PathBuf>,
}

impl ToolRow {
    #[must_use]
    pub const fn embedded(name: &'static str) -> Self {
        Self { name, required: true, installed: true, version: None, path: None }
    }

    #[must_use]
    pub const fn external(
        name: &'static str,
        presence: ToolPresence,
        version: Option<String>,
        path: Option<PathBuf>,
    ) -> Self {
        Self { name, required: presence.required, installed: presence.installed, version, path }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolPresence {
    pub required: bool,
    pub installed: bool,
}

impl ToolPresence {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctorReport {
    pub scope: GateScope,
    pub tools: Vec<ToolRow>,
    pub missing_required: Vec<String>,
    pub status: DoctorStatus,
}

impl DoctorReport {
    #[must_use]
    pub fn new(scope: GateScope, tools: Vec<ToolRow>) -> Self {
        let missing_required = tools
            .iter()
            .filter(|row| row.required && !row.installed)
            .map(|row| row.name.to_owned())
            .collect::<Vec<_>>();
        let status = status_from_missing(missing_required.is_empty());

        Self { scope, tools, missing_required, status }
    }
}

const fn status_from_missing(no_missing_required: bool) -> DoctorStatus {
    if no_missing_required { DoctorStatus::Ok } else { DoctorStatus::MissingRequiredTools }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToolKind {
    Binary,
    Dylint,
    Embedded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ToolConfig {
    name: &'static str,
    required: bool,
    kind: ToolKind,
}

impl ToolConfig {
    const fn binary(name: &'static str, required: bool) -> Self {
        Self { name, required, kind: ToolKind::Binary }
    }

    const fn dylint(required: bool) -> Self {
        Self { name: "cargo-dylint", required, kind: ToolKind::Dylint }
    }

    const fn embedded(name: &'static str) -> Self {
        Self { name, required: true, kind: ToolKind::Embedded }
    }
}

fn tool_configs_for_scope(scope: GateScope) -> Vec<ToolConfig> {
    let deny_required = matches!(scope, GateScope::Prepush | GateScope::Release);
    vec![
        ToolConfig::binary("moon", true),
        ToolConfig::binary("cargo", true),
        ToolConfig::binary("rustfmt", true),
        ToolConfig::binary("clippy-driver", true),
        ToolConfig::embedded("ast-grep"),
        ToolConfig::dylint(true),
        ToolConfig::binary("cargo-deny", deny_required),
        ToolConfig::binary("sccache", false),
    ]
}

fn probe_config(config: ToolConfig) -> Vec<ToolRow> {
    match config.kind {
        ToolKind::Binary => vec![probe_binary(config.name, config.required)],
        ToolKind::Dylint => probe_dylint(config.required),
        ToolKind::Embedded => vec![ToolRow::embedded(config.name)],
    }
}

fn executable_names(name: &str) -> Vec<String> {
    if cfg!(windows) { vec![format!("{name}.exe"), name.to_owned()] } else { vec![name.to_owned()] }
}

#[cfg(unix)]
fn is_runnable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;

    path.is_file()
        && path.metadata().is_ok_and(|metadata| metadata.permissions().mode() & 0o111 != 0)
}

#[cfg(windows)]
fn is_runnable_file(path: &Path) -> bool {
    path.is_file()
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    let raw_path = std::env::var_os("PATH")?;
    let names = executable_names(name);
    std::env::split_paths(&raw_path).find_map(|directory| {
        names.iter().map(|candidate| directory.join(candidate)).find(|path| is_runnable_file(path))
    })
}

fn probe_binary(name: &'static str, required: bool) -> ToolRow {
    find_on_path(name).map_or_else(
        || ToolRow::external(name, ToolPresence { required, installed: false }, None, None),
        |path| {
            ToolRow::external(
                name,
                ToolPresence { required, installed: true },
                probe_version(&path),
                Some(path),
            )
        },
    )
}

fn probe_version(bin_path: &Path) -> Option<String> {
    ["--version", "-V", "version"].iter().find_map(|arg| probe_version_arg(bin_path, arg))
}

fn probe_version_arg(bin_path: &Path, arg: &str) -> Option<String> {
    let Ok(output) = std::process::Command::new(bin_path).arg(arg).output() else {
        return None;
    };
    if !output.status.success() {
        return None;
    }
    extract_version(&String::from_utf8_lossy(&output.stdout))
}

fn clean_version_token(token: &str) -> String {
    token
        .trim_matches(|ch: char| !ch.is_ascii_alphanumeric() && ch != '.' && ch != '-' && ch != '_')
        .to_owned()
}

fn version_token(line: &str) -> Option<String> {
    line.split_whitespace()
        .map(clean_version_token)
        .find(|token| token.chars().any(|ch| ch.is_ascii_digit()) && token.contains('.'))
}

fn extract_version(raw: &str) -> Option<String> {
    raw.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .find_map(version_token)
        .or_else(|| raw.lines().map(str::trim).find(|line| !line.is_empty()).map(str::to_owned))
}

fn probe_dylint(required: bool) -> Vec<ToolRow> {
    let cargo_dylint_path = find_on_path("cargo-dylint");
    let dylint_link_path = find_on_path("dylint-link");
    let cargo_dylint_row = cargo_dylint_path.as_ref().map_or_else(
        || missing_cargo_dylint_row(required),
        |path| installed_cargo_dylint_row(required, path),
    );

    let lib_required = required && cargo_dylint_path.is_some();

    let library_row = probe_dylint_library_with_link(
        lib_required,
        cargo_dylint_path.as_deref(),
        dylint_link_path.as_deref(),
    );

    let dylint_link_required = lib_required && !library_row.installed;
    let dylint_link_row = probe_dylint_link(dylint_link_required, dylint_link_path);

    vec![cargo_dylint_row, dylint_link_row, library_row]
}

const fn missing_cargo_dylint_row(required: bool) -> ToolRow {
    ToolRow::external("cargo-dylint", ToolPresence { required, installed: false }, None, None)
}

fn installed_cargo_dylint_row(required: bool, path: &Path) -> ToolRow {
    let version = probe_cargo_subcommand_version("dylint").or_else(|| probe_version(path));
    ToolRow::external(
        "cargo-dylint",
        ToolPresence { required, installed: true },
        version,
        Some(path.to_owned()),
    )
}

fn probe_cargo_subcommand_version(subcommand: &str) -> Option<String> {
    let Ok(output) = std::process::Command::new("cargo").arg(subcommand).arg("--version").output()
    else {
        return None;
    };
    if !output.status.success() {
        return None;
    }
    extract_version(&String::from_utf8_lossy(&output.stdout))
}

const fn dylint_library_names() -> [&'static str; 3] {
    ["libtitania_dylint.so", "libtitania_dylint.dylib", "titania_dylint.dll"]
}

fn sibling_dylint_library(cargo_dylint_path: &Path) -> Option<PathBuf> {
    cargo_dylint_path.parent().and_then(|parent| {
        dylint_library_names().iter().map(|name| parent.join(name)).find(|path| path.is_file())
    })
}

fn env_library_paths() -> Option<std::ffi::OsString> {
    ["LD_LIBRARY_PATH", "DYLD_LIBRARY_PATH"].iter().find_map(std::env::var_os)
}

fn dylint_library_in_directory(directory: &Path) -> Option<PathBuf> {
    dylint_library_names().iter().map(|name| directory.join(name)).find(|path| path.is_file())
}

fn env_dylint_library() -> Option<PathBuf> {
    env_library_paths().and_then(|paths| {
        std::env::split_paths(&paths).find_map(|directory| dylint_library_in_directory(&directory))
    })
}

fn probe_dylint_library_with_link(
    required: bool,
    cargo_dylint_path: Option<&Path>,
    dylint_link_path: Option<&Path>,
) -> ToolRow {
    let prebuilt = cargo_dylint_path.and_then(sibling_dylint_library).or_else(env_dylint_library);

    if let Some(path) = prebuilt {
        return dylint_library_row(required, path);
    }

    match cargo_dylint_path {
        None => missing_dylint_library(required),
        Some(_) => resolve_built_on_demand(required, dylint_link_path),
    }
}

fn resolve_built_on_demand(required: bool, dylint_link_path: Option<&Path>) -> ToolRow {
    if dylint_link_path.is_none() {
        return dylint_link_missing_library(required);
    }
    built_on_demand_row(required, workspace_dylint_metadata_verdict())
}

fn built_on_demand_row(required: bool, verdict: DylintMetadataVerdict) -> ToolRow {
    match verdict {
        DylintMetadataVerdict::Names => metadata_dylint_library_row(required),
        DylintMetadataVerdict::Absent => missing_dylint_library(required),
        DylintMetadataVerdict::TooLarge => oversized_dylint_metadata_row(required),
    }
}

fn metadata_dylint_library_row(required: bool) -> ToolRow {
    ToolRow::external(
        "libtitania_dylint",
        ToolPresence { required, installed: true },
        Some("metadata/built-on-demand".to_owned()),
        None,
    )
}

fn oversized_dylint_metadata_row(required: bool) -> ToolRow {
    ToolRow::external(
        "libtitania_dylint",
        ToolPresence { required, installed: false },
        Some(format!(
            "dylint metadata too large to inspect (walk stopped after {MAX_DYLINT_METADATA_NODES} TOML nodes)"
        )),
        None,
    )
}

fn workspace_dylint_metadata_verdict() -> DylintMetadataVerdict {
    let Ok(dir) = std::env::current_dir() else {
        return DylintMetadataVerdict::Absent;
    };
    std::fs::read_to_string(dir.join("Cargo.toml"))
        .map_or(DylintMetadataVerdict::Absent, |content| dylint_metadata_verdict(&content))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DylintMetadataVerdict {
    Names,
    Absent,
    TooLarge,
}

#[must_use]
pub fn manifest_names_titania_dylint(content: &str) -> bool {
    dylint_metadata_verdict(content) == DylintMetadataVerdict::Names
}

#[must_use]
pub fn dylint_metadata_verdict(content: &str) -> DylintMetadataVerdict {
    content
        .parse::<toml_edit::DocumentMut>()
        .map_or(DylintMetadataVerdict::Absent, |document| dylint_document_verdict(&document))
}

fn dylint_document_verdict(document: &toml_edit::DocumentMut) -> DylintMetadataVerdict {
    document
        .get("workspace")
        .and_then(toml_edit::Item::as_table_like)
        .and_then(|workspace| workspace.get("metadata"))
        .and_then(toml_edit::Item::as_table_like)
        .and_then(|metadata| metadata.get("dylint"))
        .and_then(toml_edit::Item::as_table_like)
        .and_then(|dylint| dylint.get("libraries"))
        .map_or(DylintMetadataVerdict::Absent, dylint_item_verdict)
}

const MAX_DYLINT_METADATA_NODES: usize = 4096;

#[derive(Clone, Copy)]
enum TomlNode<'a> {
    Item(&'a toml_edit::Item),
    Value(&'a toml_edit::Value),
}

fn dylint_item_verdict(root: &toml_edit::Item) -> DylintMetadataVerdict {
    let mut pending = vec![TomlNode::Item(root)];
    let outcome = (0..MAX_DYLINT_METADATA_NODES).try_for_each(|_| match pending.pop() {
        None => ControlFlow::Break(DylintMetadataVerdict::Absent),
        Some(node) if toml_node_names_titania(node, &mut pending) => {
            ControlFlow::Break(DylintMetadataVerdict::Names)
        }
        Some(_) => ControlFlow::Continue(()),
    });
    match outcome {
        ControlFlow::Break(verdict) => verdict,
        ControlFlow::Continue(()) if pending.is_empty() => DylintMetadataVerdict::Absent,
        ControlFlow::Continue(()) => DylintMetadataVerdict::TooLarge,
    }
}

fn toml_node_names_titania<'a>(node: TomlNode<'a>, pending: &mut Vec<TomlNode<'a>>) -> bool {
    match node {
        TomlNode::Item(item) => expand_toml_item(item, pending),
        TomlNode::Value(value) => expand_toml_value(value, pending),
    }
}

fn expand_toml_item<'a>(item: &'a toml_edit::Item, pending: &mut Vec<TomlNode<'a>>) -> bool {
    if let Some(value) = item.as_value() {
        return expand_toml_value(value, pending);
    }
    if let Some(table) = item.as_table_like() {
        pending.extend(table.iter().map(|(_, entry)| TomlNode::Item(entry)));
        return false;
    }
    if let Some(tables) = item.as_array_of_tables() {
        pending.extend(
            tables.iter().flat_map(toml_edit::Table::iter).map(|(_, entry)| TomlNode::Item(entry)),
        );
    }
    false
}

fn expand_toml_value<'a>(value: &'a toml_edit::Value, pending: &mut Vec<TomlNode<'a>>) -> bool {
    if let Some(text) = value.as_str() {
        return text_names_titania_dylint(text);
    }
    if let Some(array) = value.as_array() {
        pending.extend(array.iter().map(TomlNode::Value));
        return false;
    }
    if let Some(table) = value.as_inline_table() {
        pending.extend(table.iter().map(|(_, entry)| TomlNode::Value(entry)));
    }
    false
}

fn text_names_titania_dylint(text: &str) -> bool {
    text.split(['/', '\\', ',']).map(str::trim).any(segment_names_titania_dylint)
}

fn segment_names_titania_dylint(segment: &str) -> bool {
    let stem = segment
        .strip_suffix(".so")
        .or_else(|| segment.strip_suffix(".dylib"))
        .or_else(|| segment.strip_suffix(".dll"))
        .map_or(segment, |trimmed| trimmed);
    matches!(stem, "titania-dylint" | "titania_dylint" | "libtitania_dylint")
}

fn missing_dylint_library(required: bool) -> ToolRow {
    ToolRow::external(
        "libtitania_dylint",
        ToolPresence { required, installed: false },
        Some("abi:unknown".to_owned()),
        None,
    )
}

fn dylint_link_missing_library(required: bool) -> ToolRow {
    ToolRow::external(
        "libtitania_dylint",
        ToolPresence { required, installed: false },
        Some("dylint-link missing (required to build libtitania_dylint from source)".to_owned()),
        None,
    )
}

fn probe_dylint_link(required: bool, path: Option<PathBuf>) -> ToolRow {
    path.map_or_else(
        || {
            ToolRow::external(
                "dylint-link",
                ToolPresence { required, installed: false },
                None,
                None,
            )
        },
        |path| {
            ToolRow::external(
                "dylint-link",
                ToolPresence { required, installed: true },
                probe_version(&path),
                Some(path),
            )
        },
    )
}

fn dylint_library_row(required: bool, path: PathBuf) -> ToolRow {
    let (installed, version) = match abi_verdict(&path) {
        AbiVerdict::Verified => (true, "abi:verified"),
        AbiVerdict::Mismatch => (false, "abi:mismatch"),
        AbiVerdict::Unverified => (true, "abi:unverified"),
    };

    ToolRow::external(
        "libtitania_dylint",
        ToolPresence { required, installed },
        Some(version.to_owned()),
        Some(path),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AbiVerdict {
    Verified,
    Mismatch,
    Unverified,
}

fn abi_verdict(path: &Path) -> AbiVerdict {
    let Ok(bytes) = std::fs::read(path) else {
        return AbiVerdict::Mismatch;
    };
    if !looks_like_dynamic_library(&bytes) || !has_dylint_markers(&bytes) {
        return AbiVerdict::Mismatch;
    }
    match (embedded_rustc_version(&bytes), active_rustc_version()) {
        (Some(library), Some(active)) if library == active => AbiVerdict::Verified,
        (Some(_), Some(_)) => AbiVerdict::Mismatch,
        _ => AbiVerdict::Unverified,
    }
}

fn has_dylint_markers(bytes: &[u8]) -> bool {
    const MARKERS: [&[u8]; 2] = [b"dylint_version", b"register_lints"];

    MARKERS.iter().all(|marker| bytes.windows(marker.len()).any(|window| window == *marker))
}

const MAX_STAMP_BYTES: usize = 128;

fn embedded_rustc_version(bytes: &[u8]) -> Option<String> {
    const MARKER: &[u8] = b"rustc version ";

    let mut stamps = bytes
        .windows(MARKER.len())
        .enumerate()
        .filter(|(_, window)| *window == MARKER)
        .filter_map(|(start, _)| stamp_at(bytes, start.checked_add(MARKER.len())?));
    let first = stamps.next()?;
    stamps.all(|stamp| stamp == first).then_some(first)
}

fn stamp_at(bytes: &[u8], start: usize) -> Option<String> {
    let rest = bytes.get(start..)?;
    let end = rest.iter().take(MAX_STAMP_BYTES).position(|byte| *byte == b')')?.checked_add(1)?;
    let text = match std::str::from_utf8(rest.get(..end)?) {
        Ok(text) => text,
        Err(_invalid_utf8) => return None,
    };
    normalize_rustc_version_identity(text)
}

fn active_rustc_version() -> Option<String> {
    let rustc = find_on_path("rustc")?;
    let output = match std::process::Command::new(rustc).arg("--version").output() {
        Ok(output) => output,
        Err(_spawn_error) => return None,
    };
    if !output.status.success() {
        return None;
    }
    parse_rustc_version_output(&String::from_utf8_lossy(&output.stdout))
}

fn parse_rustc_version_output(raw: &str) -> Option<String> {
    normalize_rustc_version_identity(raw.lines().next()?.trim().strip_prefix("rustc ")?.trim())
}

fn normalize_rustc_version_identity(candidate: &str) -> Option<String> {
    let open = candidate.find('(')?;
    let version = candidate.get(..open)?.trim();
    let parenthesized = candidate.get(open..)?;
    let valid = version.chars().next().is_some_and(|ch| ch.is_ascii_digit())
        && !version.contains(char::is_whitespace)
        && parenthesized.ends_with(')')
        && parenthesized.len() > 2;
    valid.then(|| format!("{version} {parenthesized}"))
}

fn looks_like_dynamic_library(bytes: &[u8]) -> bool {
    const MAGIC_PREFIXES: [&[u8]; 9] = [
        b"\x7fELF",
        b"MZ",
        b"\xfe\xed\xfa\xce",
        b"\xfe\xed\xfa\xcf",
        b"\xce\xfa\xed\xfe",
        b"\xcf\xfa\xed\xfe",
        b"\xca\xfe\xba\xbe",
        b"\xca\xfe\xba\xbf",
        b"\xbe\xba\xfe\xca",
    ];

    MAGIC_PREFIXES.iter().any(|magic| bytes.starts_with(magic))
}

#[must_use]
pub fn report(scope: GateScope) -> DoctorReport {
    let tools =
        tool_configs_for_scope(scope).into_iter().flat_map(probe_config).collect::<Vec<_>>();
    DoctorReport::new(scope, tools)
}

pub fn doctor_report(scope: GateScope) -> Result<DoctorReport, OutputError> {
    let report = report(scope);
    if report.tools.is_empty() {
        Err(OutputError::component_unavailable(OutputComponent::Doctor))
    } else {
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AbiVerdict, DoctorReport, DoctorStatus, DylintMetadataVerdict, abi_verdict,
        active_rustc_version, built_on_demand_row, clean_version_token,
        dylint_library_in_directory, dylint_metadata_verdict, embedded_rustc_version,
        env_library_paths, extract_version, is_runnable_file, manifest_names_titania_dylint,
        normalize_rustc_version_identity, parse_rustc_version_output,
        probe_cargo_subcommand_version, version_token,
    };
    use std::path::PathBuf;
    use titania_core::GateScope;

    fn scratch_dir(label: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("titania-doctor-{label}-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    fn library_bytes(magic: &[u8], markers: bool, stamp: Option<&str>) -> Vec<u8> {
        let mut bytes = magic.to_vec();
        bytes.extend_from_slice(b"\0padding\0");
        if markers {
            bytes.extend_from_slice(b"dylint_version\0register_lints\0");
        }
        if let Some(stamp) = stamp {
            bytes.extend_from_slice(b"rustc version ");
            bytes.extend_from_slice(stamp.as_bytes());
            bytes.push(0);
        }
        bytes
    }

    fn verdict_for(label: &str, bytes: &[u8]) -> AbiVerdict {
        let dir = scratch_dir(label);
        let path = dir.join("libtitania_dylint.so");
        std::fs::write(&path, bytes).expect("write library");
        let verdict = abi_verdict(&path);
        drop(std::fs::remove_dir_all(&dir));
        verdict
    }

    fn active() -> String {
        active_rustc_version().expect("rustc on PATH during tests")
    }

    #[test]
    fn doctor_status_names_are_stable() {
        assert_eq!(DoctorStatus::Ok.as_str(), "OK");
        assert_eq!(DoctorStatus::MissingRequiredTools.as_str(), "MissingRequiredTools");
    }

    #[cfg(unix)]
    #[test]
    fn runnable_file_needs_an_execute_bit() {
        use std::os::unix::fs::PermissionsExt;

        let dir = scratch_dir("runnable");
        let cases = [(0o755, true), (0o700, true), (0o100, true), (0o644, false), (0o600, false)];
        for (mode, expected) in cases {
            let path = dir.join(format!("tool-{mode:o}"));
            std::fs::write(&path, b"#!/bin/sh\n").expect("write tool");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode))
                .expect("set mode");
            assert_eq!(is_runnable_file(&path), expected, "mode {mode:o}");
        }
        assert!(!is_runnable_file(&dir));
        assert!(!is_runnable_file(&dir.join("missing")));
        drop(std::fs::remove_dir_all(&dir));
    }

    #[test]
    fn clean_version_token_trims_only_surrounding_punctuation() {
        assert_eq!(clean_version_token("(v1.2.3-beta_4),"), "v1.2.3-beta_4");
        assert_eq!(clean_version_token(".1.0."), ".1.0.");
        assert_eq!(clean_version_token("-1.0-"), "-1.0-");
        assert_eq!(clean_version_token("_1.0_"), "_1.0_");
        assert_eq!(clean_version_token("\"1.0\";"), "1.0");
    }

    #[test]
    fn version_token_needs_both_a_digit_and_a_dot() {
        assert_eq!(version_token("rustfmt 2024 v.x 1.8.0"), Some("1.8.0".to_owned()));
        assert_eq!(version_token("tool 2024 edition"), None);
        assert_eq!(version_token("a.b c.d"), None);
    }

    #[test]
    fn extract_version_prefers_a_version_token() {
        assert_eq!(extract_version("\n  tool 1.2.3 (abc)\n"), Some("1.2.3".to_owned()));
    }

    #[test]
    fn extract_version_falls_back_to_first_non_empty_line() {
        assert_eq!(
            extract_version("\n\n  no version here\nlater 2\n"),
            Some("no version here".to_owned())
        );
        assert_eq!(extract_version("\n \n"), None);
    }

    #[test]
    fn cargo_subcommand_version_reads_successful_output() {
        let version = probe_cargo_subcommand_version("fmt").expect("cargo fmt is installed");
        assert!(version.chars().any(|ch| ch.is_ascii_digit()), "{version}");
        assert_eq!(probe_cargo_subcommand_version("titania-no-such-subcommand"), None);
    }

    #[test]
    fn every_library_spelling_is_found_in_a_directory() {
        for name in ["libtitania_dylint.so", "libtitania_dylint.dylib", "titania_dylint.dll"] {
            let dir = scratch_dir(&format!("lookup-{name}"));
            assert_eq!(dylint_library_in_directory(&dir), None);
            let path = dir.join(name);
            std::fs::write(&path, b"lib").expect("write library");
            assert_eq!(dylint_library_in_directory(&dir), Some(path));
            drop(std::fs::remove_dir_all(&dir));
        }
    }

    #[test]
    fn env_library_paths_reads_the_loader_search_path() {
        let expected = ["LD_LIBRARY_PATH", "DYLD_LIBRARY_PATH"]
            .iter()
            .find_map(std::env::var_os)
            .expect("cargo test sets a loader search path");
        assert!(!expected.is_empty());
        assert_eq!(env_library_paths(), Some(expected));
    }

    #[test]
    fn abi_verdict_verifies_a_marked_library_built_by_the_active_compiler() {
        let bytes = library_bytes(b"\x7fELF", true, Some(&active()));
        assert_eq!(verdict_for("verified", &bytes), AbiVerdict::Verified);
    }

    #[test]
    fn abi_verdict_flags_a_library_built_by_another_compiler() {
        let bytes = library_bytes(b"\x7fELF", true, Some("0.0.1 (0000000 2000-01-01)"));
        assert_eq!(verdict_for("mismatch", &bytes), AbiVerdict::Mismatch);
    }

    #[test]
    fn abi_verdict_is_unverified_without_a_compiler_stamp() {
        let bytes = library_bytes(b"\x7fELF", true, None);
        assert_eq!(verdict_for("unverified", &bytes), AbiVerdict::Unverified);
    }

    #[test]
    fn abi_verdict_rejects_a_file_that_is_not_a_library() {
        let bytes = library_bytes(b"TEXT", true, Some(&active()));
        assert_eq!(verdict_for("not-library", &bytes), AbiVerdict::Mismatch);
    }

    #[test]
    fn abi_verdict_rejects_a_library_without_dylint_markers() {
        let bytes = library_bytes(b"\x7fELF", false, Some(&active()));
        assert_eq!(verdict_for("no-markers", &bytes), AbiVerdict::Mismatch);
    }

    #[test]
    fn abi_verdict_rejects_an_unreadable_path() {
        let dir = scratch_dir("unreadable");
        assert_eq!(abi_verdict(&dir.join("missing.so")), AbiVerdict::Mismatch);
        drop(std::fs::remove_dir_all(&dir));
    }

    #[test]
    fn normalize_rustc_version_identity_rejects_each_malformed_shape() {
        assert_eq!(
            normalize_rustc_version_identity("1.97.0-nightly (abc 2026-04-27)"),
            Some("1.97.0-nightly (abc 2026-04-27)".to_owned())
        );
        assert_eq!(normalize_rustc_version_identity("v1.0 (abc)"), None);
        assert_eq!(normalize_rustc_version_identity("1.0 beta (abc)"), None);
        assert_eq!(normalize_rustc_version_identity("1.0 (abc"), None);
        assert_eq!(normalize_rustc_version_identity("1.0 ()"), None);
        assert_eq!(normalize_rustc_version_identity("1.0 abc"), None);
    }

    fn libraries_manifest(first: &str, filler: usize) -> String {
        let entries = std::iter::once(format!("\"{first}\""))
            .chain((0..filler).map(|index| format!("\"crates/other-{index}\"")))
            .collect::<Vec<_>>()
            .join(", ");
        format!("[workspace.metadata.dylint]\nlibraries = [{entries}]\n")
    }

    #[test]
    fn metadata_walk_finishing_exactly_at_cap_is_absent_not_too_large() {
        let manifest = libraries_manifest("crates/unrelated-lint", 4094);
        assert_eq!(dylint_metadata_verdict(&manifest), DylintMetadataVerdict::Absent);
    }

    #[test]
    fn metadata_walk_exhausting_cap_with_work_left_is_too_large() {
        let manifest = libraries_manifest("crates/unrelated-lint", 4095);
        assert_eq!(dylint_metadata_verdict(&manifest), DylintMetadataVerdict::TooLarge);
        assert!(!manifest_names_titania_dylint(&manifest));
    }

    #[test]
    fn titania_hidden_past_cap_is_too_large_not_missing() {
        let manifest = libraries_manifest("crates/titania-dylint", 5000);
        assert_eq!(dylint_metadata_verdict(&manifest), DylintMetadataVerdict::TooLarge);
    }

    #[test]
    fn titania_within_cap_is_named() {
        let manifest = libraries_manifest("crates/titania-dylint", 100);
        assert_eq!(dylint_metadata_verdict(&manifest), DylintMetadataVerdict::Names);
        assert!(manifest_names_titania_dylint(&manifest));
    }

    #[test]
    fn oversized_metadata_row_is_a_distinct_failure_not_ok() {
        let row = built_on_demand_row(true, DylintMetadataVerdict::TooLarge);
        assert_eq!(row.name, "libtitania_dylint");
        assert!(!row.installed);
        assert_eq!(
            row.version.as_deref(),
            Some("dylint metadata too large to inspect (walk stopped after 4096 TOML nodes)")
        );
        let report = DoctorReport::new(GateScope::Edit, vec![row]);
        assert_eq!(report.status, DoctorStatus::MissingRequiredTools);
        assert_eq!(report.missing_required, vec!["libtitania_dylint".to_owned()]);
    }

    #[test]
    fn absent_metadata_row_still_reports_missing_library() {
        let row = built_on_demand_row(true, DylintMetadataVerdict::Absent);
        assert!(!row.installed);
        assert_eq!(row.version.as_deref(), Some("abi:unknown"));
    }

    #[test]
    fn named_metadata_row_is_built_on_demand() {
        let row = built_on_demand_row(true, DylintMetadataVerdict::Names);
        assert!(row.installed);
        assert_eq!(row.version.as_deref(), Some("metadata/built-on-demand"));
    }

    #[test]
    fn embedded_rustc_version_extracts_compiler_identity() {
        let bytes = b"\x7fELF noise rustc version 1.97.0-nightly (ca9a134e0 2026-04-26) tail";
        assert_eq!(
            embedded_rustc_version(bytes).as_deref(),
            Some("1.97.0-nightly (ca9a134e0 2026-04-26)")
        );
    }

    #[test]
    fn embedded_rustc_version_absent_without_compiler_stamp() {
        let bytes = b"\x7fELFsynthetic-dylint-fixture\0dylint_version\0register_lints\0";
        assert_eq!(embedded_rustc_version(bytes), None);
    }

    #[test]
    fn embedded_rustc_version_rejects_unterminated_stamp() {
        let bytes = b"rustc version 1.97.0-nightly (ca9a134e0 2026-04-26";
        assert_eq!(embedded_rustc_version(bytes), None);
    }

    #[test]
    fn parse_rustc_version_output_normalizes_active_toolchain() {
        let raw = "rustc 1.97.0-nightly (ca9a134e0 2026-04-26)\nbinary: rustc\n";
        assert_eq!(
            parse_rustc_version_output(raw).as_deref(),
            Some("1.97.0-nightly (ca9a134e0 2026-04-26)")
        );
    }

    #[test]
    fn parse_rustc_version_output_rejects_foreign_text() {
        assert_eq!(parse_rustc_version_output("cargo 1.97.0\n"), None);
        assert_eq!(parse_rustc_version_output(""), None);
    }

    #[test]
    fn metadata_manifest_naming_titania_hyphen_is_detected() {
        let manifest = r#"
[workspace.metadata.dylint]
libraries = [{ path = "crates/titania-dylint" }]
"#;
        assert!(manifest_names_titania_dylint(manifest));
    }

    #[test]
    fn metadata_manifest_naming_titania_underscore_is_detected() {
        let manifest = r#"
[workspace.metadata.dylint]
libraries = [{ path = "crates/titania_dylint" }]
"#;
        assert!(manifest_names_titania_dylint(manifest));
    }

    #[test]
    fn metadata_manifest_naming_unrelated_library_is_rejected() {
        let manifest = r#"
[workspace.metadata.dylint]
libraries = [{ path = "crates/unrelated-lint" }]
"#;
        assert!(!manifest_names_titania_dylint(manifest));
    }

    #[test]
    fn manifest_without_dylint_metadata_is_rejected() {
        let manifest = r#"
[package]
name = "foo"

[workspace]
members = ["crates/foo"]
"#;
        assert!(!manifest_names_titania_dylint(manifest));
    }

    #[test]
    fn titania_reference_without_metadata_header_is_rejected() {
        let manifest = r#"
[dependencies]
titania-dylint = { path = "crates/titania-dylint" }
"#;
        assert!(!manifest_names_titania_dylint(manifest));
    }

    #[test]
    fn metadata_array_of_tables_naming_titania_is_detected() {
        let manifest = r#"
[[workspace.metadata.dylint.libraries]]
path = "crates/unrelated-lint"

[[workspace.metadata.dylint.libraries]]
path = "crates/titania-dylint"
"#;
        assert!(manifest_names_titania_dylint(manifest));
    }

    #[test]
    fn metadata_array_of_tables_without_titania_is_rejected() {
        let manifest = r#"
[[workspace.metadata.dylint.libraries]]
path = "crates/unrelated-lint"

[[workspace.metadata.dylint.libraries]]
git = "https://example.invalid/other-lint"
"#;
        assert!(!manifest_names_titania_dylint(manifest));
    }

    #[test]
    fn metadata_plain_string_array_naming_titania_library_file_is_detected() {
        let manifest = r#"
[workspace.metadata.dylint]
libraries = ["target/unrelated.so", "target/release/libtitania_dylint.so"]
"#;
        assert!(manifest_names_titania_dylint(manifest));
    }

    #[test]
    fn metadata_nested_inline_values_naming_titania_are_detected() {
        let manifest = r#"
[workspace.metadata.dylint]
libraries = [[{ pattern = ["other", { path = "crates/titania_dylint" }] }]]
"#;
        assert!(manifest_names_titania_dylint(manifest));
    }

    #[test]
    fn metadata_nested_inline_values_without_titania_are_rejected() {
        let manifest = r#"
[workspace.metadata.dylint]
libraries = [[{ pattern = ["other", { path = "crates/titania-dylint-extra" }] }], 7, true]
"#;
        assert!(!manifest_names_titania_dylint(manifest));
    }

    #[test]
    fn a_library_must_name_the_same_compiler_everywhere() {
        let active = active();
        let cases = [
            (format!("unknown ) rustc version {active}"), AbiVerdict::Verified),
            (format!("{active} rustc version {active}"), AbiVerdict::Verified),
            (format!("{active} rustc version 0.0.1 (000 2000-01-01)"), AbiVerdict::Unverified),
        ];
        for (index, (stamp, expected)) in cases.into_iter().enumerate() {
            let bytes = library_bytes(b"\x7fELF", true, Some(&stamp));
            assert_eq!(verdict_for(&format!("stamps-{index}"), &bytes), expected, "{stamp}");
        }
    }
}
