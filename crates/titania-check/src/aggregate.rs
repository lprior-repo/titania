use std::{
    io,
    path::{Path, PathBuf},
};

use titania_aggregate::{
    ObligationSet, ReaderError, ReportAssemblyError, assemble_report_with_obligations,
    build_quality_receipt, compute_evidence_digest, read_lane_artifacts,
};
use titania_core::{
    DiagnosticSeverity, Digest, GateScope, Lane, LaneOutcome, LaneReceipt, PolicyDiagnostic,
    QualityReceipt, ReceiptDigests, Report, ReportKind, TargetProject, WorkspacePath,
};
use titania_policy::{
    ExceptionError, PolicyDefaults, PolicyDigest, ProfileError, parse_exceptions, parse_profile,
};

use crate::profile_paths;

const RUSTC_TOOL: &str = "rustc";
const CARGO_TOOL: &str = "cargo";
const VERSION_ARG: &str = "--version";
const RUSTUP_HOME_VAR: &str = "RUSTUP_HOME";
const RUSTUP_HOME_SUFFIX: &str = ".rustup";
const TOOLCHAINS_DIR: &str = "toolchains";
const TOOLCHAIN_BIN_DIR: &str = "bin";
const RUST_TOOLCHAIN_FILE: &str = "rust-toolchain.toml";
const RUST_TOOLCHAIN_LEGACY_FILE: &str = "rust-toolchain";
const RUSTUP_SETTINGS_FILE: &str = "settings.toml";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReportJson {
    json: String,
    status: ReportStatus,
}

fn document(json: &str) -> Option<serde_json::Value> {
    let Ok(parsed) = serde_json::from_str(json) else {
        return None;
    };
    Some(parsed)
}

fn covers_scope(entries: &[serde_json::Value], scope: GateScope) -> bool {
    let ran = entries.iter().map(|entry| entry.get("lane").and_then(serde_json::Value::as_str));
    ran.eq(scope.lanes().iter().map(|lane| Some(lane.name())))
}

impl ReportJson {
    #[must_use]
    pub(crate) fn from_worker(
        json: String,
        status: ReportStatus,
        scope: GateScope,
    ) -> Option<Self> {
        let parsed = document(&json)?;
        let variant = parsed.get("variant")?.as_str()?;
        let ran = parsed.get("per_lane").and_then(serde_json::Value::as_array);
        let complete = ran.is_some_and(|entries| covers_scope(entries, scope));
        let trusted = complete || status == ReportStatus::PolicyError;
        (trusted && variant == format!("{status:?}")).then_some(Self { json, status })
    }

    #[must_use]
    pub(crate) fn json(&self) -> &str {
        &self.json
    }

    #[must_use]
    pub(crate) const fn status(&self) -> ReportStatus {
        self.status
    }

    #[must_use]
    pub(crate) fn render_human(&self) -> String {
        render_report_human(&self.json)
    }

    pub(crate) fn render_sarif(&self) -> Result<String, titania_output::sarif::SarifError> {
        titania_output::sarif::render_sarif_from_report_json(&self.json, env!("CARGO_PKG_VERSION"))
    }

    pub(crate) fn render_github(
        &self,
    ) -> Result<String, titania_output::github::GithubOutputError> {
        titania_output::github::render_github_from_report_json(&self.json)
    }

    pub(crate) fn render_junit(&self) -> Result<String, titania_output::junit::JunitOutputError> {
        titania_output::junit::render_junit_from_report_json(&self.json)
    }

    pub(crate) fn render_markdown(
        &self,
    ) -> Result<String, titania_output::markdown::MarkdownOutputError> {
        titania_output::markdown::render_markdown_from_report_json(&self.json)
    }

    pub(crate) fn render_codeclimate(
        &self,
    ) -> Result<String, titania_output::codeclimate::CodeClimateError> {
        titania_output::codeclimate::render_codeclimate_from_report_json(&self.json)
    }

    pub(crate) fn render_checkstyle(
        &self,
    ) -> Result<String, titania_output::checkstyle::CheckstyleOutputError> {
        titania_output::checkstyle::render_checkstyle_from_report_json(&self.json)
    }

    pub(crate) fn render_csv(&self) -> Result<String, titania_output::csv_export::CsvOutputError> {
        titania_output::csv_export::render_csv_from_report_json(&self.json)
    }

    pub(crate) fn render_html(
        &self,
    ) -> Result<String, titania_output::html_report::HtmlOutputError> {
        titania_output::html_report::render_html_from_report_json(&self.json)
    }
}

fn render_report_human(json: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(json) {
        Ok(parsed) => render_parsed_report(&parsed),
        Err(error) => render_unparseable_report(json, &error),
    }
}

fn render_unparseable_report(json: &str, error: &serde_json::Error) -> String {
    format!(
        "titania-check aggregate report — status: unknown\nUnparseable report JSON: {error}\n\nRaw report:\n{json}"
    )
}

fn render_parsed_report(parsed: &serde_json::Value) -> String {
    let variant = parsed
        .get("variant")
        .and_then(serde_json::Value::as_str)
        .map_or("unknown", std::convert::identity);
    let gate_failures = parsed
        .get("gate_failures")
        .and_then(serde_json::Value::as_array)
        .map_or(0, std::vec::Vec::len);
    let code_findings = parsed
        .get("code_findings")
        .and_then(serde_json::Value::as_array)
        .map_or(0, std::vec::Vec::len);
    let per_lane =
        parsed.get("per_lane").and_then(serde_json::Value::as_array).map_or(0, std::vec::Vec::len);

    let mut lines = Vec::new();
    lines.push(format!("titania-check aggregate report — status: {variant}"));
    lines.push(String::new());
    lines.push(format!("Gate failures: {gate_failures}"));
    lines.push(format!("Code findings: {code_findings}"));
    lines.push(format!("Lanes evaluated: {per_lane}"));
    lines.extend(gate_failure_lines(parsed));
    lines.push(String::new());
    lines.push(format!("Report variant: {variant}"));
    lines.join("\n")
}
fn gate_failure_lines(parsed: &serde_json::Value) -> Vec<String> {
    parsed.get("gate_failures").and_then(|v| v.as_array()).map_or_else(Vec::new, |gates| {
        gates.iter().enumerate().filter_map(gate_failure_reason).collect::<Vec<_>>()
    })
}

fn gate_failure_reason((i, gate): (usize, &serde_json::Value)) -> Option<String> {
    let (kind, details) = gate.as_object()?.iter().next()?;
    let text = ["reason", "evidence", "tool"]
        .iter()
        .find_map(|field| details.get(field).and_then(serde_json::Value::as_str));
    match (kind.as_str(), text) {
        ("InfraFailure", Some(reason)) => Some(format!("  gate failure {i}: {}", reason.trim())),
        (kind, Some(text)) => Some(format!("  gate failure {i}: {kind}: {}", text.trim())),
        (kind, None) => Some(format!("  gate failure {i}: {kind}")),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReportStatus {
    Pass,
    Reject,
    PolicyError,
    InputError,
}

impl ReportStatus {
    #[must_use]
    const fn from_report(report: &Report) -> Self {
        match report.kind() {
            ReportKind::Pass => Self::Pass,
            ReportKind::Reject => Self::Reject,
            ReportKind::PolicyError => Self::PolicyError,
            ReportKind::InputError => Self::InputError,
        }
    }
}

pub(crate) fn report_json(
    target_root: &Path,
    scope: GateScope,
) -> Result<ReportJson, AggregateError> {
    let outcomes = || read_lane_artifacts(target_root, scope).map_err(AggregateError::Read);
    build_report(target_root, scope, outcomes)
}

pub(crate) fn report_from_outcomes(
    target_root: &Path,
    scope: GateScope,
    outcomes: Vec<(Lane, LaneOutcome)>,
) -> Result<ReportJson, AggregateError> {
    build_report(target_root, scope, || Ok(outcomes))
}

fn build_report(
    target_root: &Path,
    scope: GateScope,
    outcomes: impl FnOnce() -> Result<Vec<(Lane, LaneOutcome)>, AggregateError>,
) -> Result<ReportJson, AggregateError> {
    let diagnostics = policy_diagnostics(target_root)?;
    if !diagnostics.is_empty() {
        let report = Report::policy_error(diagnostics);
        let status = ReportStatus::from_report(&report);
        return serde_json::to_string(&report)
            .map(|json| ReportJson { json, status })
            .map_err(AggregateError::Serialize);
    }
    let lane_artifacts = outcomes()?;
    let receipt = quality_receipt(target_root, scope, &lane_artifacts)?;
    let entries: Box<[_]> = lane_artifacts
        .into_iter()
        .map(|(lane, outcome)| titania_core::PerLaneEntry::new(lane, outcome))
        .collect();
    let obligations = ObligationSet::all_required(scope);
    let report = assemble_report_with_obligations(
        &obligations,
        entries,
        receipt,
        diagnostics,
        Box::new([]),
    )?;
    let status = ReportStatus::from_report(&report);
    serde_json::to_string(&report)
        .map(|json| ReportJson { json, status })
        .map_err(AggregateError::Serialize)
}

fn policy_diagnostics(target_root: &Path) -> Result<Box<[PolicyDiagnostic]>, AggregateError> {
    let mut diagnostics = Vec::new();
    if let Some(diagnostic) = profile_file_diagnostic(target_root)? {
        diagnostics.push(diagnostic);
    }
    if let Some(diagnostic) = exceptions_file_diagnostic(target_root)? {
        diagnostics.push(diagnostic);
    }
    Ok(diagnostics.into_boxed_slice())
}

fn profile_file_diagnostic(target_root: &Path) -> Result<Option<PolicyDiagnostic>, AggregateError> {
    let Some(content) = read_optional_text(&profile_paths::policy_file(target_root))? else {
        return Ok(None);
    };
    Ok(parse_profile(&content).err().as_ref().map(profile_diagnostic))
}

fn exceptions_file_diagnostic(
    target_root: &Path,
) -> Result<Option<PolicyDiagnostic>, AggregateError> {
    let Some(content) = read_optional_text(&profile_paths::exceptions_file(target_root))? else {
        return Ok(None);
    };
    let today = policy_today(target_root)?;
    Ok(parse_exceptions(&content, &today).err().as_ref().map(exception_diagnostic))
}

fn profile_diagnostic(error: &ProfileError) -> PolicyDiagnostic {
    policy_diagnostic(
        format!("invalid strict-ai policy profile: {}", profile_error_detail(error)),
        profile_paths::POLICY_PATH,
    )
}

fn exception_diagnostic(error: &ExceptionError) -> PolicyDiagnostic {
    policy_diagnostic(
        format!("{}: {}", error.code(), exception_error_detail(error)),
        profile_paths::EXCEPTIONS_PATH,
    )
}

fn policy_diagnostic(message: String, relative: &str) -> PolicyDiagnostic {
    match WorkspacePath::new(relative) {
        Ok(path) => PolicyDiagnostic::new(message, Some(path), DiagnosticSeverity::Error),
        Err(_invalid_path) => PolicyDiagnostic::new(message, None, DiagnosticSeverity::Error),
    }
}

fn profile_error_detail(error: &ProfileError) -> String {
    match error {
        ProfileError::ParseError { message } => format!("{message}"),
        ProfileError::MissingField { field } => format!("missing required field: {field}"),
        ProfileError::InvalidField { field, message } => format!("{field}: {message}"),
    }
}

fn exception_error_detail(error: &ExceptionError) -> String {
    match error {
        ExceptionError::ParseError { message } => format!("{message}"),
        ExceptionError::MissingField { field } => format!("missing required field: {field}"),
        ExceptionError::InvalidField { field, message } => format!("{field}: {message}"),
        ExceptionError::ExceptionExpired { rule_id, expires_on, today } => {
            format!("exception for rule {rule_id} expired on {expires_on} (today {today})")
        }
    }
}

fn policy_today(_target_root: &Path) -> Result<String, AggregateError> {
    titania_lanes::time_util::utc_today()
        .map_err(|error| AggregateError::PolicyDate(error.to_string()))
}

#[derive(Debug)]
pub(crate) enum AggregateError {
    Read(ReaderError),
    Receipt(titania_aggregate::ReceiptBuilderError),
    Report(ReportAssemblyError),
    Serialize(serde_json::Error),
    Digest(std::io::Error),
    ToolchainProbe(String),
    PolicyDate(String),
}

impl AggregateError {
    #[must_use]
    pub(crate) const fn is_internal(&self) -> bool {
        matches!(self, Self::Serialize(_) | Self::Digest(_) | Self::PolicyDate(_))
    }

    #[must_use]
    pub(crate) fn diagnostic(&self) -> String {
        match self {
            Self::Read(error) => format!("InputError: aggregate artifact read failed: {error}"),
            Self::Receipt(error) => format!("InputError: aggregate receipt failed: {error}"),
            Self::Report(error) => format!("InputError: aggregate report failed: {error}"),
            Self::Serialize(error) => serialize_diagnostic(error),
            Self::Digest(error) => format!("InternalError: aggregate digest failed: {error}"),
            Self::ToolchainProbe(error) => toolchain_probe_diagnostic(error),
            Self::PolicyDate(error) => format!("InternalError: policy date probe failed: {error}"),
        }
    }
}

fn serialize_diagnostic(error: &serde_json::Error) -> String {
    format!("InternalError: aggregate serialization failed: {error}")
}

fn toolchain_probe_diagnostic(error: &str) -> String {
    format!("InternalError: toolchain digest probe failed: {error}")
}

impl From<titania_aggregate::ReceiptBuilderError> for AggregateError {
    fn from(error: titania_aggregate::ReceiptBuilderError) -> Self {
        Self::Receipt(error)
    }
}

impl From<ReportAssemblyError> for AggregateError {
    fn from(error: ReportAssemblyError) -> Self {
        Self::Report(error)
    }
}

fn quality_receipt(
    target_root: &Path,
    scope: GateScope,
    lane_artifacts: &[(Lane, LaneOutcome)],
) -> Result<QualityReceipt, AggregateError> {
    let digests = receipt_digests(target_root)?;
    let lanes =
        lane_artifacts.iter().map(lane_receipt).collect::<Result<Vec<_>, _>>()?.into_boxed_slice();
    build_quality_receipt(scope, digests, lanes).map_err(Into::into)
}

fn lane_receipt((lane, outcome): &(Lane, LaneOutcome)) -> Result<LaneReceipt, AggregateError> {
    let digest = lane_outcome_digest(outcome)?;
    Ok(LaneReceipt::new(*lane, digest, outcome.is_pass()))
}

fn lane_outcome_digest(outcome: &LaneOutcome) -> Result<Digest, AggregateError> {
    match outcome {
        LaneOutcome::Clean { evidence } => compute_evidence_digest(evidence).map_err(Into::into),
        LaneOutcome::Findings { .. } | LaneOutcome::Failed { .. } | LaneOutcome::Skipped { .. } => {
            serde_json::to_vec(outcome)
                .map(|payload| Digest::from_bytes(&payload))
                .map_err(AggregateError::Serialize)
        }
    }
}

fn receipt_digests(target_root: &Path) -> Result<ReceiptDigests, AggregateError> {
    let source = source_tree_digest(target_root)?;
    let lock = digest_optional_file(&target_root.join("Cargo.lock"), b"missing-cargo-lock")?;
    let policy = policy_digest(target_root)?;
    let toolchain = toolchain_digest(target_root)?;
    Ok(ReceiptDigests::new(source, lock, policy, toolchain))
}

fn source_tree_digest(target_root: &Path) -> Result<Digest, AggregateError> {
    let files = source_digest_files(target_root)?;
    let mut payload = String::new();
    files.iter().try_for_each(|path| append_source_file(target_root, path, &mut payload))?;
    Ok(Digest::from_bytes(payload.as_bytes()))
}

fn source_digest_files(target_root: &Path) -> Result<Vec<PathBuf>, AggregateError> {
    let mut files = Vec::new();
    collect_source_digest_files(target_root, target_root, &mut files)?;
    files.sort();
    Ok(files)
}

fn collect_source_digest_files(
    target_root: &Path,
    dir: &Path,
    files: &mut Vec<PathBuf>,
) -> Result<(), AggregateError> {
    std::fs::read_dir(dir)
        .map_err(AggregateError::Digest)?
        .try_for_each(|entry| collect_source_digest_entry(target_root, entry, files))
}

fn collect_source_digest_entry(
    target_root: &Path,
    entry: io::Result<std::fs::DirEntry>,
    files: &mut Vec<PathBuf>,
) -> Result<(), AggregateError> {
    let entry = entry.map_err(AggregateError::Digest)?;
    let file_type = entry.file_type().map_err(AggregateError::Digest)?;
    if file_type.is_symlink() {
        return Ok(());
    }
    let path = entry.path();
    if file_type.is_dir() && !skip_source_digest_dir(target_root, &path) {
        return collect_source_digest_files(target_root, &path, files);
    }
    if file_type.is_file() && include_source_digest_file(&path) {
        files.push(path);
    }
    Ok(())
}

fn skip_source_digest_dir(target_root: &Path, path: &Path) -> bool {
    let inner = path.strip_prefix(target_root).map_or(path, |inner| inner);
    let below_source = inner.components().any(|part| part.as_os_str() == "src");
    path.file_name().and_then(|name| name.to_str()).is_some_and(|name| {
        matches!(name, ".beads" | ".git" | ".moon" | ".titania" | ".worktrees")
            || (name == "target" && !below_source)
    })
}

fn include_source_digest_file(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "rs")
        || path.file_name().and_then(|name| name.to_str()).is_some_and(|name| {
            matches!(name, "Cargo.toml" | "rustfmt.toml" | "clippy.toml" | "deny.toml")
        })
}

fn append_source_file(
    target_root: &Path,
    path: &Path,
    payload: &mut String,
) -> Result<(), AggregateError> {
    let relative = path.strip_prefix(target_root).map_err(|err| {
        AggregateError::Digest(io::Error::other(format!("source path escaped root: {err}")))
    })?;
    let bytes = std::fs::read(path).map_err(AggregateError::Digest)?;
    let normalized_path = relative.to_string_lossy().replace('\\', "/");
    push_segment(payload, "source_path", &normalized_path);
    push_segment(payload, "source_bytes", &String::from_utf8_lossy(&bytes));
    Ok(())
}

fn policy_digest(target_root: &Path) -> Result<Digest, AggregateError> {
    let policy_toml = read_optional_text(&profile_paths::policy_file(target_root))?;
    let exceptions_toml = read_optional_text(&profile_paths::exceptions_file(target_root))?;
    let deny_toml = read_optional_text(&target_root.join("deny.toml"))?;
    let clippy_toml = read_optional_text(&target_root.join("clippy.toml"))?;
    let digest = PolicyDigest::compute(
        &PolicyDefaults::embedded(),
        policy_toml.as_deref(),
        exceptions_toml.as_deref(),
        deny_toml.as_deref(),
        clippy_toml.as_deref(),
    );
    Ok(digest.digest().clone())
}

fn toolchain_digest(target_root: &Path) -> Result<Digest, AggregateError> {
    let rustc_version = probe_version(target_root, RUSTC_TOOL, &[VERSION_ARG])?;
    let cargo_version = probe_version(target_root, CARGO_TOOL, &[VERSION_ARG])?;
    let toolchain_toml = read_optional_text(&target_root.join("rust-toolchain.toml"))?;
    let toolchain_legacy = read_optional_text(&target_root.join("rust-toolchain"))?;
    let toolchain_text = toolchain_toml.or(toolchain_legacy);

    let mut payload = String::new();
    push_segment(&mut payload, "rustc_version", &rustc_version);
    push_segment(&mut payload, "cargo_version", &cargo_version);
    push_optional_segment(&mut payload, "rust_toolchain_toml", toolchain_text.as_deref());
    Ok(Digest::from_bytes(payload.as_bytes()))
}

fn probe_version(
    target_root: &Path,
    program: &str,
    args: &[&str],
) -> Result<String, AggregateError> {
    let target = toolchain_target_project(target_root)?;
    let program_path = resolve_toolchain_program(target_root, program)?;
    let program_text = program_path.to_string_lossy().into_owned();
    let output = titania_lanes::CommandIn::new(&target, program_text.as_str())
        .and_then(|mut cmd| cmd.args(args).run_capture_raw())
        .map_err(|error| AggregateError::ToolchainProbe(error.to_string()))?;
    if !output.success() {
        return Err(AggregateError::ToolchainProbe(format!(
            "{program} {} exited with {status}",
            args.join(" "),
            status = output.status(),
        )));
    }
    let text = String::from_utf8(output.into_stdout())
        .map_err(|error| AggregateError::ToolchainProbe(error.to_string()))?
        .trim()
        .to_owned();
    if text.is_empty() {
        return Err(AggregateError::ToolchainProbe(format!(
            "{program} {} produced empty stdout",
            args.join(" ")
        )));
    }
    Ok(text)
}

fn toolchain_target_project(target_root: &Path) -> Result<TargetProject, AggregateError> {
    let text = target_root.to_str().ok_or_else(|| {
        AggregateError::ToolchainProbe("target root is not valid UTF-8".to_owned())
    })?;
    serde_json::from_value::<TargetProject>(serde_json::Value::String(text.to_owned()))
        .map_err(|error| AggregateError::ToolchainProbe(error.to_string()))
}

fn resolve_toolchain_program(target_root: &Path, program: &str) -> Result<PathBuf, AggregateError> {
    let rustup_home = crate::resolve_real_home(RUSTUP_HOME_VAR, RUSTUP_HOME_SUFFIX)
        .map_err(|error| AggregateError::ToolchainProbe(error.to_string()))?;
    let name = resolve_toolchain_name(target_root, &rustup_home)?;
    let candidate =
        rustup_home.join(TOOLCHAINS_DIR).join(name).join(TOOLCHAIN_BIN_DIR).join(program);
    if candidate.is_file() {
        Ok(candidate)
    } else {
        Err(AggregateError::ToolchainProbe(format!(
            "resolved toolchain program is missing: {}",
            candidate.display()
        )))
    }
}

fn resolve_toolchain_name(
    target_root: &Path,
    rustup_home: &Path,
) -> Result<String, AggregateError> {
    let installed = installed_toolchain_dirs(&rustup_home.join(TOOLCHAINS_DIR))?;
    pinned_channel(target_root)?.map_or_else(
        || default_toolchain(rustup_home, &installed),
        |channel| pinned_toolchain(&installed, &channel),
    )
}

fn installed_toolchain_dirs(toolchains_dir: &Path) -> Result<Vec<String>, AggregateError> {
    let mut names = Vec::new();
    std::fs::read_dir(toolchains_dir)
        .map_err(|error| AggregateError::ToolchainProbe(error.to_string()))?
        .try_for_each(|entry| collect_toolchain_dir(entry, &mut names))?;
    names.sort();
    Ok(names)
}

fn collect_toolchain_dir(
    entry: io::Result<std::fs::DirEntry>,
    names: &mut Vec<String>,
) -> Result<(), AggregateError> {
    let entry = entry.map_err(|error| AggregateError::ToolchainProbe(error.to_string()))?;
    if !entry.path().is_dir() {
        return Ok(());
    }
    if let Some(name) = entry.file_name().to_str() {
        names.push(name.to_owned());
    }
    Ok(())
}

fn pinned_toolchain(installed: &[String], channel: &str) -> Result<String, AggregateError> {
    let matches: Vec<&String> = installed
        .iter()
        .filter(|name| {
            name.as_str() == channel
                || name.strip_prefix(channel).is_some_and(|rest| rest.starts_with('-'))
        })
        .collect();
    match matches.as_slice() {
        [only] => Ok((*only).clone()),
        [] => Err(AggregateError::ToolchainProbe(format!(
            "pinned toolchain {channel} is not installed"
        ))),
        _ => Err(AggregateError::ToolchainProbe(format!(
            "pinned toolchain {channel} matches multiple installed toolchains"
        ))),
    }
}

fn default_toolchain(rustup_home: &Path, installed: &[String]) -> Result<String, AggregateError> {
    let settings = read_toolchain_text(&rustup_home.join(RUSTUP_SETTINGS_FILE))?;
    let configured = match settings.as_deref() {
        Some(text) => settings_default_toolchain(text)?,
        None => None,
    };
    match configured {
        Some(name) if installed.iter().any(|entry| entry == &name) => Ok(name),
        Some(name) => Err(AggregateError::ToolchainProbe(format!(
            "default toolchain {name} is not installed"
        ))),
        None => match installed {
            [only] => Ok(only.clone()),
            _ => Err(AggregateError::ToolchainProbe(
                "cannot resolve the active toolchain".to_owned(),
            )),
        },
    }
}

#[derive(Debug, serde::Deserialize)]
struct ToolchainFile {
    toolchain: ToolchainTable,
}

#[derive(Debug, serde::Deserialize)]
struct ToolchainTable {
    #[serde(default)]
    channel: Option<String>,
}

#[derive(Debug, serde::Deserialize)]
struct RustupSettings {
    #[serde(default)]
    default_toolchain: Option<String>,
}

fn pinned_channel(target_root: &Path) -> Result<Option<String>, AggregateError> {
    let toml_text = read_optional_text(&target_root.join(RUST_TOOLCHAIN_FILE))?;
    if let Some(text) = toml_text.as_deref() {
        return pinned_channel_from_toml(text).map(Some);
    }
    let legacy_text = read_optional_text(&target_root.join(RUST_TOOLCHAIN_LEGACY_FILE))?;
    Ok(legacy_text
        .as_deref()
        .and_then(|text| text.lines().next())
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned))
}

fn pinned_channel_from_toml(text: &str) -> Result<String, AggregateError> {
    let document = toml_edit::de::from_str::<ToolchainFile>(text)
        .map_err(|error| AggregateError::ToolchainProbe(error.to_string()))?;
    document.toolchain.channel.ok_or_else(|| {
        AggregateError::ToolchainProbe(
            "rust-toolchain.toml does not declare a toolchain channel".to_owned(),
        )
    })
}

fn settings_default_toolchain(text: &str) -> Result<Option<String>, AggregateError> {
    let document = toml_edit::de::from_str::<RustupSettings>(text)
        .map_err(|error| AggregateError::ToolchainProbe(error.to_string()))?;
    Ok(document.default_toolchain)
}

fn read_toolchain_text(path: &Path) -> Result<Option<String>, AggregateError> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(AggregateError::ToolchainProbe(err.to_string())),
    }
}

fn push_segment(payload: &mut String, label: &str, text: &str) {
    payload.push_str(label);
    push_len(payload, text.len());
    payload.push_str(text);
}

fn push_optional_segment(payload: &mut String, label: &str, text: Option<&str>) {
    const ABSENT_MARKER: &str = "<absent>";
    push_segment(payload, label, text.map_or(ABSENT_MARKER, std::convert::identity));
}

fn push_len(payload: &mut String, len: usize) {
    payload.push(':');
    payload.push_str(&len.to_string());
    payload.push(':');
}

fn read_optional_text(path: &Path) -> Result<Option<String>, AggregateError> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(AggregateError::Digest(err)),
    }
}

fn digest_optional_file(path: &Path, missing_marker: &[u8]) -> Result<Digest, AggregateError> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Digest::from_bytes(&bytes)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Digest::from_bytes(missing_marker)),
        Err(err) => Err(AggregateError::Digest(err)),
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{
        AggregateError, collect_source_digest_files, default_toolchain, pinned_toolchain,
        read_toolchain_text,
    };

    fn scratch(tag: u32) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("titania-aggregate-{}-{tag}", std::process::id()));
        drop(std::fs::remove_dir_all(&root));
        std::fs::create_dir_all(&root).expect("create scratch dir");
        root
    }

    fn write(root: &Path, relative: &str) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().expect("file has a parent")).expect("mkdir");
        std::fs::write(path, "x").expect("write file");
    }

    #[test]
    fn source_digest_walk_keeps_sources_and_config_only() {
        let root = scratch(line!());
        write(&root, "Cargo.toml");
        write(&root, "deny.toml");
        write(&root, "README.md");
        write(&root, "src/lib.rs");
        write(&root, "src/notes.txt");
        write(&root, "target/debug/build.rs");
        let mut files = Vec::new();
        collect_source_digest_files(&root, &root, &mut files).expect("walk succeeds");
        let mut relative: Vec<PathBuf> = files
            .iter()
            .map(|path| path.strip_prefix(&root).expect("under root").to_path_buf())
            .collect();
        relative.sort();
        drop(std::fs::remove_dir_all(&root));
        assert_eq!(
            relative,
            vec![
                PathBuf::from("Cargo.toml"),
                PathBuf::from("deny.toml"),
                PathBuf::from("src/lib.rs")
            ]
        );
    }

    #[test]
    fn pinned_toolchain_reports_a_missing_channel() {
        let installed = vec![String::from("stable-x86_64-unknown-linux-gnu")];
        match pinned_toolchain(&installed, "nightly-2026-04-27") {
            Err(AggregateError::ToolchainProbe(message)) => {
                assert!(message.ends_with("is not installed"), "{message}");
            }
            other => panic!("expected a missing toolchain, got {other:?}"),
        }
    }

    #[test]
    fn configured_default_toolchain_must_be_installed() {
        let rustup_home = scratch(line!());
        std::fs::write(rustup_home.join("settings.toml"), "default_toolchain = \"beta\"\n")
            .expect("write settings");
        let installed = vec![String::from("stable")];
        let result = default_toolchain(&rustup_home, &installed);
        drop(std::fs::remove_dir_all(&rustup_home));
        assert!(matches!(result, Err(AggregateError::ToolchainProbe(_))), "{result:?}");
    }

    #[test]
    fn missing_toolchain_file_reads_as_absent() {
        let root = scratch(line!());
        let result = read_toolchain_text(&root.join("rust-toolchain.toml"));
        drop(std::fs::remove_dir_all(&root));
        assert!(matches!(result, Ok(None)), "{result:?}");
    }

    #[test]
    fn digest_failures_are_internal_and_probe_failures_are_not() {
        assert!(AggregateError::Digest(std::io::Error::other("disk")).is_internal());
        assert!(AggregateError::PolicyDate(String::from("clock")).is_internal());
        assert!(!AggregateError::ToolchainProbe(String::from("missing")).is_internal());
    }

    #[test]
    fn a_single_installed_toolchain_is_the_default_without_settings() {
        let rustup_home = scratch(line!());
        let single = default_toolchain(&rustup_home, &[String::from("stable")]);
        let several =
            default_toolchain(&rustup_home, &[String::from("stable"), String::from("beta")]);
        drop(std::fs::remove_dir_all(&rustup_home));
        assert!(matches!(&single, Ok(name) if name == "stable"), "{single:?}");
        assert!(matches!(several, Err(AggregateError::ToolchainProbe(_))), "{several:?}");
    }
}
