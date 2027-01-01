use std::{
    io::Read,
    path::{Path, PathBuf},
};

use titania_core::{LaneFailure, TargetProject};
use toml_edit::{Item, Value};

use crate::{LaneReport, RuleId};

const LIB_TITANIA_DYLINT: &str = "libtitania_dylint";
const RULE_DYLINT_INFRA: &str = "DYLINT_INFRA_FAILURE";
const TITANIA_DYLINT_LIB_ENV: &str = "TITANIA_DYLINT_LIB";
const NIGHTLY_ENV: &str = "TITANIA_DYLINT_NIGHTLY";
pub(crate) const PINNED_NIGHTLY: &str = "nightly-2026-08-21";
const PINNED_COMMIT: &str = "8925ea358a0f265ca61026aadc7ecc506c545cbe";
const TITANIA_DYLINT_PACKAGE: &str = "titania-dylint";
const TITANIA_DYLINT_CRATE: &str = "titania_dylint";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DylintLibrarySource {
    Env,
    Sibling,
    PinnedNightly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DylintLoad {
    Metadata,
    LibraryPath { source: DylintLibrarySource, path: PathBuf },
}

impl DylintLoad {
    #[must_use]
    pub fn lib_path(&self) -> Option<&Path> {
        match self {
            Self::Metadata => None,
            Self::LibraryPath { path, .. } => Some(path.as_path()),
        }
    }
}

fn cargo_dylint_available(target: &TargetProject) -> bool {
    crate::command::CommandIn::new(target, "cargo")
        .and_then(|mut cmd| cmd.inherit_env().args(&["dylint", "--help"]).run_capture_raw())
        .is_ok_and(|output| output.success())
}
#[derive(Debug)]
pub enum DylintProbe {
    Ready(DylintLoad),
    Infra(LaneFailure, LaneReport),
}

impl DylintProbe {
    #[must_use]
    pub const fn is_ready(&self) -> bool {
        matches!(self, Self::Ready(_))
    }

    #[must_use]
    pub const fn load(&self) -> Option<&DylintLoad> {
        match self {
            Self::Ready(load) => Some(load),
            Self::Infra(_, _) => None,
        }
    }

    #[must_use]
    pub const fn failure(&self) -> Option<&LaneFailure> {
        match self {
            Self::Ready(_) => None,
            Self::Infra(failure, _) => Some(failure),
        }
    }
}

#[must_use]
pub fn probe_dylint_toolchain(target: &TargetProject) -> DylintProbe {
    if let Some(selection) = std::env::var_os(NIGHTLY_ENV) {
        return probe_nightly(target, &selection).map_or_else(infra_probe, DylintProbe::Ready);
    }
    if !cargo_dylint_available(target) {
        return unavailable_probe("cargo-dylint", String::from("subcommand unavailable"));
    }

    let probe = match probe_libtitania_dylint(target) {
        Ok(probe) => probe,
        Err(failure) => return infra_probe(failure),
    };

    match probe {
        LibraryProbe::Compatible(load) => DylintProbe::Ready(load),
        LibraryProbe::Absent => unavailable_probe(
            LIB_TITANIA_DYLINT,
            format!(
                "{LIB_TITANIA_DYLINT} unavailable: no plugin library found by env/metadata/sibling lookup"
            ),
        ),
        LibraryProbe::Incompatible { path, reason } => unavailable_probe(
            LIB_TITANIA_DYLINT,
            format!("{LIB_TITANIA_DYLINT} ABI mismatch at {}: {reason}", path.display()),
        ),
    }
}

fn nightly_failure(detail: &str) -> LaneFailure {
    LaneFailure::Infra {
        tool: String::from(LIB_TITANIA_DYLINT),
        reason: format!("{NIGHTLY_ENV}={PINNED_NIGHTLY}: {detail}"),
    }
}

fn probe_nightly(
    target: &TargetProject,
    selection: &std::ffi::OsStr,
) -> Result<DylintLoad, LaneFailure> {
    if selection != PINNED_NIGHTLY || env_library_path().is_some() {
        return Err(nightly_failure(&format!(
            "requires exactly {PINNED_NIGHTLY} and no {TITANIA_DYLINT_LIB_ENV}"
        )));
    }
    let output = crate::command::CommandIn::new(target, "rustup")
        .and_then(|mut cmd| {
            cmd.inherit_env().args(&["run", PINNED_NIGHTLY, "rustc", "-vV"]).run_capture_raw()
        })
        .map_err(|error| nightly_failure(&format!("cannot query rustup: {error}")))?;
    if !output.success() {
        return Err(nightly_failure("rustup could not run the pinned compiler"));
    }
    let verbose = output
        .stdout_str()
        .map_err(|error| nightly_failure(&format!("invalid compiler output: {error}")))?;
    let (host, stamp) = nightly_identity(verbose)?;
    let path = std::env::current_exe()
        .map_err(|error| nightly_failure(&format!("cannot locate Titania: {error}")))?
        .with_file_name(format!(
            "{}titania_dylint@{PINNED_NIGHTLY}-{host}{}",
            std::env::consts::DLL_PREFIX,
            std::env::consts::DLL_SUFFIX
        ));
    if let Some(reason) = abi_check(&path) {
        return Err(nightly_failure(&reason));
    }
    if let Some(reason) = library_mismatch(&path, &stamp) {
        return Err(nightly_failure(&reason));
    }
    Ok(DylintLoad::LibraryPath { source: DylintLibrarySource::PinnedNightly, path })
}

fn nightly_identity(verbose: &str) -> Result<(&str, String), LaneFailure> {
    let field = |prefix: &str| verbose.lines().find_map(|line| line.strip_prefix(prefix));
    if field("commit-hash: ") != Some(PINNED_COMMIT) {
        return Err(nightly_failure("wrong compiler commit"));
    }
    let host = field("host: ")
        .filter(|host| !host.is_empty() && toolchain_name(host) == Some(*host))
        .ok_or_else(|| nightly_failure("missing or invalid host triple"))?;
    let stamp = parse_rustc_version_output(verbose)
        .ok_or_else(|| nightly_failure("missing compiler identity"))?;
    Ok((host, stamp))
}

#[derive(Debug)]
enum LibraryProbe {
    Compatible(DylintLoad),
    Absent,
    Incompatible { path: std::path::PathBuf, reason: String },
}

fn probe_libtitania_dylint(target: &TargetProject) -> Result<LibraryProbe, LaneFailure> {
    let sibling_path = sibling_library_path()?;
    let probe = resolve_libtitania_dylint(
        env_library_path(),
        workspace_metadata_dylint_configured(target.as_std_path()),
        sibling_path,
    );
    Ok(match probe {
        LibraryProbe::Compatible(DylintLoad::LibraryPath { source, path }) => {
            match rustc_version_mismatch(&path, target) {
                Some(reason) => LibraryProbe::Incompatible { path, reason },
                None => LibraryProbe::Compatible(DylintLoad::LibraryPath { source, path }),
            }
        }
        other => other,
    })
}

fn rustc_version_mismatch(path: &Path, target: &TargetProject) -> Option<String> {
    let Some(active) = active_rustc_version(target) else {
        return Some(String::from("rustc --version does not name the active toolchain"));
    };
    library_mismatch(path, &active)
}

fn library_mismatch(path: &Path, active: &str) -> Option<String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => return Some(format!("cannot read the library: {error}")),
    };
    let Some(embedded) = embedded_rustc_version(&bytes) else {
        return Some(String::from("library does not name one rustc version it was built with"));
    };
    (embedded != active).then(|| {
        format!(
            "library was built with rustc version {embedded} but the active toolchain is rustc {active}"
        )
    })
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

fn active_rustc_version(target: &TargetProject) -> Option<String> {
    let mut command = match crate::command::CommandIn::new(target, "rustc") {
        Ok(command) => command,
        Err(_command_error) => return None,
    };
    let _ = command.inherit_env().args(&["--version"]);
    let output = match command.run_capture_raw() {
        Ok(output) => output,
        Err(_command_error) => return None,
    };
    if !output.success() {
        return None;
    }
    let stdout = match output.stdout_str() {
        Ok(stdout) => stdout,
        Err(_stdout_error) => return None,
    };
    parse_rustc_version_output(stdout)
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

fn resolve_libtitania_dylint(
    env_path: Option<PathBuf>,
    metadata_names_titania: bool,
    sibling_path: Option<PathBuf>,
) -> LibraryProbe {
    if let Some(path) = env_path {
        return probe_library_path(DylintLibrarySource::Env, path);
    }
    if metadata_names_titania {
        return LibraryProbe::Compatible(DylintLoad::Metadata);
    }
    sibling_path
        .map_or(LibraryProbe::Absent, |path| probe_library_path(DylintLibrarySource::Sibling, path))
}

fn env_library_path() -> Option<PathBuf> {
    std::env::var_os(TITANIA_DYLINT_LIB_ENV).map(PathBuf::from)
}

fn probe_library_path(source: DylintLibrarySource, path: PathBuf) -> LibraryProbe {
    if !path.is_file() {
        return LibraryProbe::Incompatible {
            path,
            reason: String::from("configured library path is not a file"),
        };
    }
    if path.to_str().is_none() {
        return LibraryProbe::Incompatible {
            path,
            reason: String::from("configured library path is not valid UTF-8"),
        };
    }
    if let Some(reason) = abi_check(&path) {
        return LibraryProbe::Incompatible { path, reason };
    }
    LibraryProbe::Compatible(DylintLoad::LibraryPath { source, path })
}

fn workspace_metadata_dylint_configured(root: &Path) -> bool {
    match std::fs::read_to_string(root.join("Cargo.toml")) {
        Ok(content) => cargo_manifest_names_titania_dylint(&content),
        Err(_error) => false,
    }
}

fn cargo_manifest_names_titania_dylint(content: &str) -> bool {
    content.parse::<toml_edit::DocumentMut>().is_ok_and(|document| metadata_libraries(&document))
}

fn metadata_libraries(document: &toml_edit::DocumentMut) -> bool {
    document
        .get("workspace")
        .and_then(Item::as_table_like)
        .and_then(|workspace| workspace.get("metadata"))
        .and_then(Item::as_table_like)
        .and_then(|metadata| metadata.get("dylint"))
        .and_then(Item::as_table_like)
        .and_then(|dylint| dylint.get("libraries"))
        .is_some_and(metadata_item_names_titania)
}

fn metadata_item_names_titania(item: &Item) -> bool {
    if let Some(value) = item.as_value() {
        return metadata_value_names_titania(value);
    }
    if let Some(table) = item.as_table() {
        return metadata_table_names_titania(table);
    }
    item.as_array_of_tables().is_some_and(|tables| tables.iter().any(metadata_table_names_titania))
}

fn metadata_table_names_titania(table: &toml_edit::Table) -> bool {
    table.iter().any(|(_key, item)| item.as_value().is_some_and(metadata_value_names_titania))
}

fn metadata_value_names_titania(value: &Value) -> bool {
    if let Some(text) = value.as_str() {
        return metadata_string_names_titania(text);
    }
    if let Some(array) = value.as_array() {
        return array.iter().any(metadata_array_value_names_titania);
    }
    value.as_inline_table().is_some_and(metadata_inline_table_names_titania)
}

fn metadata_array_value_names_titania(value: &Value) -> bool {
    if let Some(text) = value.as_str() {
        return metadata_string_names_titania(text);
    }
    value.as_inline_table().is_some_and(metadata_inline_table_names_titania)
}

fn metadata_inline_table_names_titania(table: &toml_edit::InlineTable) -> bool {
    table.iter().any(|(_key, value)| metadata_value_names_titania(value))
}

fn metadata_string_names_titania(value: &str) -> bool {
    value.split(['/', '\\']).any(metadata_segment_names_titania)
}

fn metadata_segment_names_titania(segment: &str) -> bool {
    let candidate = strip_dynamic_library_extension(segment);
    candidate == TITANIA_DYLINT_PACKAGE
        || candidate == TITANIA_DYLINT_CRATE
        || candidate == LIB_TITANIA_DYLINT
}

fn strip_dynamic_library_extension(segment: &str) -> &str {
    if let Some(stripped) = segment.strip_suffix(".so") {
        return stripped;
    }
    if let Some(stripped) = segment.strip_suffix(".dylib") {
        return stripped;
    }
    if let Some(stripped) = segment.strip_suffix(".dll") {
        return stripped;
    }
    segment
}

fn sibling_library_path() -> Result<Option<PathBuf>, LaneFailure> {
    let exe = std::env::current_exe().map_err(|error| LaneFailure::Infra {
        tool: String::from(LIB_TITANIA_DYLINT),
        reason: format!(
            "cannot determine current executable for dylint sibling library lookup: {error}"
        ),
    })?;
    let Some(dir) = exe.parent() else {
        return Ok(None);
    };
    Ok(dylint_library_names().into_iter().map(|name| dir.join(name)).find(|path| path.is_file()))
}

fn dylint_library_names() -> [String; 3] {
    [
        format!("{LIB_TITANIA_DYLINT}.so"),
        format!("{LIB_TITANIA_DYLINT}.dylib"),
        String::from("titania_dylint.dll"),
    ]
}

fn abi_check(path: &Path) -> Option<String> {
    let mut head = [0_u8; 4];
    let read = std::fs::File::open(path).and_then(|mut file| file.read_exact(&mut head));
    if let Err(error) = read {
        return Some(format!("cannot read library header at {}: {error}", path.display()));
    }
    (!is_dynamic_library_magic(head)).then(|| {
        format!(
            "library at {} is not a dynamic library (missing ELF/Mach-O/PE magic; got bytes {head:02x?})",
            path.display(),
        )
    })
}

const fn is_dynamic_library_magic(head: [u8; 4]) -> bool {
    let [b0, b1, b2, b3] = head;
    if b0 == 0x7f && b1 == b'E' && b2 == b'L' && b3 == b'F' {
        return true;
    }
    if b0 == 0xfe && b1 == 0xed && b2 == 0xfa && (b3 == 0xce || b3 == 0xcf) {
        return true;
    }
    if b0 == 0xce && b1 == 0xfa && b2 == 0xed && b3 == 0xfe {
        return true;
    }
    if b0 == 0xcf && b1 == 0xfa && b2 == 0xed && b3 == 0xfe {
        return true;
    }
    if b0 == b'M' && b1 == b'Z' {
        return true;
    }
    false
}

#[must_use]
pub(crate) fn path_needs_staging(path: &Path) -> bool {
    path.file_name().and_then(|name| name.to_str()).is_none_or(|name| !name.contains('@'))
}

fn active_toolchain_string(target: &TargetProject) -> Result<String, LaneFailure> {
    let output = crate::command::CommandIn::new(target, "rustup")
        .and_then(|mut cmd| cmd.inherit_env().args(&["show", "active-toolchain"]).run_capture_raw())
        .map_err(|error| LaneFailure::Infra {
            tool: String::from(LIB_TITANIA_DYLINT),
            reason: format!(
                "cannot run rustup show active-toolchain for dylint library staging: {error}"
            ),
        })?;
    if !output.success() {
        return Err(LaneFailure::Infra {
            tool: String::from(LIB_TITANIA_DYLINT),
            reason: String::from(
                "rustup show active-toolchain reported failure for dylint library staging",
            ),
        });
    }
    let stdout = output.stdout_str().map_err(|error| LaneFailure::Infra {
        tool: String::from(LIB_TITANIA_DYLINT),
        reason: format!(
            "rustup show active-toolchain output is not UTF-8 for dylint library staging: {error}"
        ),
    })?;
    toolchain_name(stdout).map(str::to_owned).ok_or_else(|| LaneFailure::Infra {
        tool: String::from(LIB_TITANIA_DYLINT),
        reason: String::from(
            "rustup show active-toolchain did not print a plain toolchain name for dylint library staging",
        ),
    })
}

fn toolchain_name(stdout: &str) -> Option<&str> {
    stdout.split_ascii_whitespace().next().filter(|name| {
        name.chars().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_' | '+'))
    })
}

fn toolchain_library_filename(toolchain: &str) -> String {
    format!(
        "{}{TITANIA_DYLINT_CRATE}@{toolchain}{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX,
    )
}

fn create_staging_dir() -> Option<PathBuf> {
    let base = std::env::temp_dir();
    let pid = std::process::id();
    (0_u32..=100).find_map(|suffix| {
        let path = base.join(format!("titania-dylint-{pid}-{suffix}"));
        private_dir_builder().create(&path).is_ok().then_some(path)
    })
}

#[cfg(unix)]
fn private_dir_builder() -> std::fs::DirBuilder {
    use std::os::unix::fs::DirBuilderExt;

    let mut builder = std::fs::DirBuilder::new();
    let _ = builder.mode(0o700);
    builder
}

#[cfg(windows)]
fn private_dir_builder() -> std::fs::DirBuilder {
    std::fs::DirBuilder::new()
}

pub(crate) struct DylintLibStaging {
    dir: PathBuf,
    lib_path: PathBuf,
}

impl DylintLibStaging {
    #[must_use]
    pub(crate) fn lib_path(&self) -> &Path {
        &self.lib_path
    }

    pub(crate) fn stage(source: &Path, target: &TargetProject) -> Result<Self, LaneFailure> {
        let toolchain = active_toolchain_string(target)?;
        let dir = create_staging_dir().ok_or_else(|| LaneFailure::Infra {
            tool: String::from(LIB_TITANIA_DYLINT),
            reason: String::from("cannot create temp directory for dylint library staging"),
        })?;
        let lib_path = dir.join(toolchain_library_filename(&toolchain));
        let staging = Self { dir, lib_path };
        let _copied =
            std::fs::copy(source, &staging.lib_path).map_err(|err| LaneFailure::Infra {
                tool: String::from(LIB_TITANIA_DYLINT),
                reason: format!(
                    "cannot stage dylint library to {}: {err}",
                    staging.lib_path.display()
                ),
            })?;
        Ok(staging)
    }
}

impl Drop for DylintLibStaging {
    fn drop(&mut self) {
        let _cleanup_result = std::fs::remove_dir_all(&self.dir);
    }
}

fn infra_probe(failure: LaneFailure) -> DylintProbe {
    match infra_report(failure.tool()) {
        Ok(report) => DylintProbe::Infra(failure, report),
        Err(report_failure) => DylintProbe::Infra(report_failure, LaneReport::new()),
    }
}

fn unavailable_probe(tool: &str, reason: String) -> DylintProbe {
    infra_probe(LaneFailure::Infra { tool: tool.to_owned(), reason })
}

fn infra_report(tool: &str) -> Result<LaneReport, LaneFailure> {
    let mut report = LaneReport::new();
    let rule = RuleId::new(RULE_DYLINT_INFRA).map_err(|err| LaneFailure::Infra {
        tool: String::from("titania-dylint"),
        reason: format!("invalid Dylint infra rule id {RULE_DYLINT_INFRA}: {err}"),
    })?;

    report.push(crate::Finding::new(rule, tool, 0, format!("{tool} is unavailable")));
    Ok(report)
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path};

    use super::{
        DylintLibrarySource, DylintLoad, LibraryProbe, active_rustc_version,
        cargo_manifest_names_titania_dylint, embedded_rustc_version, parse_rustc_version_output,
        path_needs_staging, resolve_libtitania_dylint, rustc_version_mismatch,
    };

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
        let bytes = b"\x7fELFfake-dylint-library";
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
    fn metadata_must_name_titania_library() {
        let unrelated = r#"
[workspace.metadata.dylint]
libraries = [{ path = "crates/unrelated-lint" }]
"#;
        let titania = r#"
[workspace.metadata.dylint]
libraries = [{ path = "crates/titania-dylint" }]
"#;

        assert!(!cargo_manifest_names_titania_dylint(unrelated));
        assert!(cargo_manifest_names_titania_dylint(titania));
    }

    #[test]
    fn env_library_path_wins_over_metadata_and_sibling() {
        let temp = tempfile::tempdir().expect("tempdir must be created");
        let env_path = write_fake_library(temp.path(), "env_libtitania_dylint.so");
        let sibling_path = write_fake_library(temp.path(), "sibling_libtitania_dylint.so");

        let probe = resolve_libtitania_dylint(Some(env_path.clone()), true, Some(sibling_path));

        let LibraryProbe::Compatible(DylintLoad::LibraryPath { source, path }) = probe else {
            panic!("env path must resolve to a concrete library load");
        };
        assert_eq!(source, DylintLibrarySource::Env);
        assert_eq!(path, env_path);
    }

    #[test]
    fn metadata_wins_over_sibling_when_it_names_titania() {
        let temp = tempfile::tempdir().expect("tempdir must be created");
        let sibling_path = write_fake_library(temp.path(), "sibling_libtitania_dylint.so");

        let probe = resolve_libtitania_dylint(None, true, Some(sibling_path));

        let LibraryProbe::Compatible(DylintLoad::Metadata) = probe else {
            panic!("Titania metadata must resolve to metadata load mode");
        };
    }

    fn crate_target() -> titania_core::TargetProject {
        crate::discover_target(Path::new(env!("CARGO_MANIFEST_DIR")))
            .expect("titania-lanes crate root must be a discoverable target")
    }

    #[test]
    fn infra_probe_is_not_ready_and_reports_its_failure() {
        let probe =
            super::unavailable_probe("cargo-dylint", String::from("subcommand unavailable"));
        assert!(!probe.is_ready());
        assert!(probe.load().is_none());
        let failure = probe.failure().expect("infra probe must expose its failure");
        assert_eq!(failure.tool(), "cargo-dylint");
    }

    #[test]
    fn ready_probe_is_ready_without_failure() {
        let probe = super::DylintProbe::Ready(DylintLoad::Metadata);
        assert!(probe.is_ready());
        assert!(probe.failure().is_none());
        assert!(probe.load().is_some());
    }

    #[test]
    fn probe_only_reports_missing_cargo_dylint_when_it_is_missing() {
        let target = crate_target();
        let available = super::cargo_dylint_available(&target);
        let probe = super::probe_dylint_toolchain(&target);
        let missing_subcommand = probe.failure().is_some_and(|failure| {
            failure.tool() == "cargo-dylint"
                && matches!(failure, titania_core::LaneFailure::Infra { reason, .. } if reason == "subcommand unavailable")
        });
        assert_eq!(missing_subcommand, !available);
    }

    #[test]
    fn active_rustc_version_reads_the_running_compiler() {
        let version = super::active_rustc_version(&crate_target())
            .expect("rustc --version must succeed in the test environment");
        assert!(version.contains('('), "unexpected rustc identity {version}");
    }

    #[test]
    fn normalize_rustc_version_identity_rejects_each_malformed_shape() {
        use super::normalize_rustc_version_identity as norm;
        assert_eq!(norm("1.97.0 (abc 2026-01-01)").as_deref(), Some("1.97.0 (abc 2026-01-01)"));
        assert_eq!(norm("x1.97.0 (abc)"), None);
        assert_eq!(norm("1.97 .0 (abc)"), None);
        assert_eq!(norm("1.97.0 (abc"), None);
        assert_eq!(norm("1.97.0 ()"), None);
        assert_eq!(norm("1.97.0 abc)"), None);
        assert_eq!(norm(" (abc)"), None);
    }

    #[test]
    fn each_titania_library_spelling_names_titania() {
        for name in [
            "titania-dylint",
            "titania_dylint",
            "libtitania_dylint",
            "libtitania_dylint.so",
            "libtitania_dylint.dylib",
            "titania_dylint.dll",
        ] {
            assert!(super::metadata_segment_names_titania(name), "{name} must name Titania");
        }
        for name in ["", "titania", "other_dylint", "libtitania_dylint.a"] {
            assert!(!super::metadata_segment_names_titania(name), "{name} must not name Titania");
        }
    }

    #[test]
    fn dynamic_library_magic_accepts_every_known_header() {
        let known: [[u8; 4]; 7] = [
            [0x7f, b'E', b'L', b'F'],
            [0xfe, 0xed, 0xfa, 0xce],
            [0xfe, 0xed, 0xfa, 0xcf],
            [0xce, 0xfa, 0xed, 0xfe],
            [0xcf, 0xfa, 0xed, 0xfe],
            [b'M', b'Z', 0x90, 0x00],
            [b'M', b'Z', 0x00, 0x11],
        ];
        for head in known {
            assert!(super::is_dynamic_library_magic(head), "{head:02x?} must be accepted");
        }
    }

    #[test]
    fn dynamic_library_magic_rejects_every_partial_header() {
        let full: [[u8; 4]; 5] = [
            [0x7f, b'E', b'L', b'F'],
            [0xfe, 0xed, 0xfa, 0xce],
            [0xfe, 0xed, 0xfa, 0xcf],
            [0xce, 0xfa, 0xed, 0xfe],
            [0xcf, 0xfa, 0xed, 0xfe],
        ];
        for pattern in full {
            for mask in 0u8..15 {
                let head: [u8; 4] = std::array::from_fn(|index| {
                    if mask & (1 << index) == 0 { 0x01 } else { pattern[index] }
                });
                assert!(!super::is_dynamic_library_magic(head), "{head:02x?} must be rejected");
            }
        }
        assert!(!super::is_dynamic_library_magic([b'M', 0x01, 0x01, 0x01]));
        assert!(!super::is_dynamic_library_magic([0x01, b'Z', 0x01, 0x01]));
        assert!(!super::is_dynamic_library_magic([0xfe, 0xed, 0xfa, 0xcd]));
    }

    #[test]
    fn create_staging_dir_makes_a_fresh_directory() {
        let dir = super::create_staging_dir().expect("staging dir must be created");
        assert!(dir.is_dir(), "{} must exist", dir.display());
        assert!(dir.starts_with(std::env::temp_dir()));
        fs::remove_dir(&dir).expect("staging dir must be removable");
    }

    fn write_fake_library(dir: &Path, name: &str) -> std::path::PathBuf {
        let path = dir.join(name);
        fs::write(&path, b"\x7fELFfake-dylint-library").expect("fake library file must be written");
        path
    }

    #[test]
    fn only_unversioned_library_names_need_staging() {
        assert!(path_needs_staging(Path::new("/libs/libtitania_dylint.so")));
        assert!(!path_needs_staging(Path::new("/libs/libtitania_dylint@nightly-2026-04-27.so")));
    }

    #[test]
    fn rustc_version_mismatch_is_reported_only_for_a_different_compiler() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = titania_core::TargetProject::try_from_path_string(
            camino::Utf8Path::from_path(dir.path()).expect("utf-8 temp path"),
        )
        .expect("absolute temp path");
        let Some(active) = active_rustc_version(&target) else {
            return;
        };
        let same = dir.path().join("same.so");
        fs::write(&same, format!("\x7fELF rustc version {active} tail")).expect("write same");
        assert_eq!(rustc_version_mismatch(&same, &target), None);
        let other = dir.path().join("other.so");
        fs::write(&other, "\x7fELF rustc version 0.0.1-nightly (0000000 2000-01-01) tail")
            .expect("write other");
        assert!(rustc_version_mismatch(&other, &target).is_some());
    }

    #[test]
    fn a_library_without_one_readable_stamp_is_incompatible() {
        let target = crate_target();
        let dir = tempfile::tempdir().expect("tempdir");
        let active = active_rustc_version(&target).expect("rustc on PATH during tests");
        let stamps = [
            (String::new(), false),
            (format!("rustc version {active}"), true),
            (format!("rustc version unknown ) rustc version {active}"), true),
            (format!("rustc version {active} rustc version {active}"), true),
            (format!("rustc version {active} rustc version 0.0.1 (000 2000-01-01)"), false),
            (format!("rustc version {}{active}", "x".repeat(200)), false),
        ];
        for (stamp, compatible) in stamps {
            let path = dir.path().join("lib.so");
            fs::write(&path, format!("\x7fELF {stamp} tail")).expect("write library");
            assert_eq!(rustc_version_mismatch(&path, &target).is_none(), compatible, "{stamp}");
        }
        assert!(rustc_version_mismatch(&dir.path().join("missing.so"), &target).is_some());
    }

    #[test]
    fn a_file_shorter_than_the_magic_is_not_a_library() {
        let dir = tempfile::tempdir().expect("tempdir");
        let short = dir.path().join("short.so");
        fs::write(&short, b"\x7fEL").expect("write short file");
        assert!(super::abi_check(&short).is_some());
        assert_eq!(super::abi_check(&write_fake_library(dir.path(), "full.so")), None);
    }

    #[test]
    fn only_a_plain_toolchain_name_is_used_in_the_staged_file_name() {
        let plain = "nightly-2026-04-27-x86_64-unknown-linux-gnu";
        assert_eq!(super::toolchain_name(&format!("{plain} (default)\n")), Some(plain));
        for printed in ["", "/tmp/evil (overridden)", "../evil", "a\\b", "a@b"] {
            assert_eq!(super::toolchain_name(printed), None, "{printed}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_staging_folder_is_private_and_removed_when_the_copy_fails() {
        use std::os::unix::fs::PermissionsExt;

        let dir = super::create_staging_dir().expect("staging dir must be created");
        let mode = fs::metadata(&dir).expect("metadata").permissions().mode();
        fs::remove_dir(&dir).expect("staging dir must be removable");
        assert_eq!(mode & 0o777, 0o700);

        let missing = Path::new("/nonexistent/libtitania_dylint.so");
        assert!(super::DylintLibStaging::stage(missing, &crate_target()).is_err());
        assert!(!dir.exists(), "{} must be removed", dir.display());
    }
}
