mod parse;

use std::{ffi::OsString, path::PathBuf};

use titania_core::{GateScope, Lane};

type ValueTail<'a> = (&'a str, &'a [String]);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cli {
    pub command: Command,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Check(CheckOptions),
    RunLane { lane: Lane },
    Aggregate(AggregateOptions),
    Doctor(DoctorOptions),
    Explain { rule_id: String },
    ListRules(ListRulesOptions),
    PolicyAudit(PolicyAuditOptions),
    Diff(DiffOptions),
    Stats(StatsOptions),
    InitException(InitExceptionOptions),
    Filter(FilterOptions),
    Merge(MergeOptions),
    PruneExceptions(PruneExceptionsOptions),
    Baseline(BaselineOptions),
    VerifyReceipt(VerifyReceiptOptions),
    Trend(TrendOptions),
    SetupHermetic,
    VerifyProductionProofs,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckOptions {
    pub scope: GateScope,
    emit: EmitFormat,
    out: Option<PathBuf>,
}
impl CheckOptions {
    #[must_use]
    pub const fn emit(&self) -> EmitFormat {
        self.emit
    }

    #[must_use]
    pub const fn out(&self) -> Option<&PathBuf> {
        self.out.as_ref()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AggregateOptions {
    pub scope: GateScope,
    emit: EmitFormat,
    out: Option<PathBuf>,
}
impl AggregateOptions {
    #[must_use]
    pub const fn emit(&self) -> EmitFormat {
        self.emit
    }

    #[must_use]
    pub const fn out(&self) -> Option<&PathBuf> {
        self.out.as_ref()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DoctorOptions {
    pub scope: GateScope,
    emit: EmitFormat,
}

impl DoctorOptions {
    #[must_use]
    pub const fn emit(self) -> EmitFormat {
        self.emit
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListRulesOptions {
    pub prefix: Option<String>,
    pub source: Option<String>,
    emit: EmitFormat,
}

impl ListRulesOptions {
    #[must_use]
    pub const fn emit(&self) -> EmitFormat {
        self.emit
    }
}

impl Default for ListRulesOptions {
    fn default() -> Self {
        Self { prefix: None, source: None, emit: EmitFormat::Human }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PolicyAuditOptions {
    pub warn_days: u32,
    emit: EmitFormat,
}

impl PolicyAuditOptions {
    #[must_use]
    pub const fn emit(self) -> EmitFormat {
        self.emit
    }
}

impl Default for PolicyAuditOptions {
    fn default() -> Self {
        Self { warn_days: 14, emit: EmitFormat::Human }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffOptions {
    pub baseline: PathBuf,
    pub current: PathBuf,
    pub fail_on_regression: bool,
    emit: EmitFormat,
}

impl DiffOptions {
    #[must_use]
    pub const fn emit(&self) -> EmitFormat {
        self.emit
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatsOptions {
    pub report: PathBuf,
    emit: EmitFormat,
}

impl StatsOptions {
    #[must_use]
    pub const fn emit(&self) -> EmitFormat {
        self.emit
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InitExceptionOptions {
    pub rule_id: String,
    pub path: String,
    pub owner: String,
    pub reason: String,
    pub review: String,
    pub days: u32,
    pub write: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterOptions {
    pub report: PathBuf,
    pub rule: Option<String>,
    pub lane: Option<String>,
    pub file_prefix: Option<String>,
    pub effect: Option<String>,
    emit: EmitFormat,
    out: Option<PathBuf>,
}

impl FilterOptions {
    #[must_use]
    pub const fn emit(&self) -> EmitFormat {
        self.emit
    }

    #[must_use]
    pub const fn out(&self) -> Option<&PathBuf> {
        self.out.as_ref()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeOptions {
    pub reports: Vec<PathBuf>,
    emit: EmitFormat,
    out: Option<PathBuf>,
}

impl MergeOptions {
    #[must_use]
    pub const fn emit(&self) -> EmitFormat {
        self.emit
    }

    #[must_use]
    pub const fn out(&self) -> Option<&PathBuf> {
        self.out.as_ref()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PruneExceptionsOptions {
    pub write: bool,
    emit: EmitFormat,
}

impl PruneExceptionsOptions {
    #[must_use]
    pub const fn emit(self) -> EmitFormat {
        self.emit
    }
}

impl Default for PruneExceptionsOptions {
    fn default() -> Self {
        Self { write: false, emit: EmitFormat::Human }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaselineOptions {
    pub action: BaselineAction,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BaselineAction {
    Create {
        report: PathBuf,
        out: Option<PathBuf>,
    },
    Check {
        baseline: PathBuf,
        report: PathBuf,
        emit: EmitFormat,
        out: Option<PathBuf>,
        fail_on_new: bool,
    },
    Ratchet {
        baseline: PathBuf,
        report: PathBuf,
        out: Option<PathBuf>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyReceiptOptions {
    pub report: PathBuf,
    pub expect_policy_digest: Option<String>,
    pub expect_source_digest: Option<String>,
    pub expect_toolchain_digest: Option<String>,
    emit: EmitFormat,
}

impl VerifyReceiptOptions {
    #[must_use]
    pub const fn emit(&self) -> EmitFormat {
        self.emit
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrendOptions {
    pub reports: Vec<PathBuf>,
    emit: EmitFormat,
}

impl TrendOptions {
    #[must_use]
    pub const fn emit(&self) -> EmitFormat {
        self.emit
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmitFormat {
    Human,
    Json,
    Sarif,
    Github,
    Junit,
    Markdown,
    CodeClimate,
    Checkstyle,
    Csv,
    Html,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliError {
    HelpRequested(String),
    VersionRequested(String),
    NonUtf8Argument(String),
    UnknownSubcommand(String),
    UnknownFlag(String),
    MissingValue(&'static str),
    UnknownScope(String),
    UnknownEmit(String),
    UnknownLane(String),
    MissingLaneName,
    ExtraArgument { command: &'static str, value: String },
    MissingRuleId,
    InvalidRuleId { value: String, reason: String },
    AggregateScopeRequired,
    InvalidWarnDays(String),
    MissingDiffReports,
    MissingStatsReport,
    MissingRequiredFlag(&'static str),
    InvalidDays(String),
    MissingFilterReport,
    MissingMergeReports,
    MissingBaselineAction,
    UnknownBaselineAction(String),
    MissingBaselineArgs(&'static str),
    MissingVerifyReceiptReport,
    MissingTrendReports,
}

impl Cli {
    pub fn parse_from_os<I>(args: I) -> Result<Self, CliError>
    where
        I: IntoIterator<Item = OsString>,
    {
        parse::parse_from_os(args)
    }
}

impl CliError {
    #[must_use]
    pub fn diagnostic(&self) -> String {
        match self {
            Self::HelpRequested(text) | Self::VersionRequested(text) => text.clone(),
            Self::NonUtf8Argument(value) => diagnostic_non_utf8(value),
            Self::UnknownSubcommand(value) => format!("InputError: unknown subcommand '{value}'"),
            Self::UnknownFlag(value) => format!("InputError: unknown flag '{value}'"),
            Self::MissingValue(flag) => format!("InputError: missing value for {flag}"),
            Self::UnknownScope(value) => format!(
                "InputError: unknown scope '{value}'; expected one of: edit, prepush, release"
            ),
            Self::UnknownEmit(value) => format!("InputError: unknown emit format '{value}'"),
            Self::UnknownLane(value) => format!(
                "InputError: unknown lane '{value}'; expected one of: fmt, compile, clippy, ast-grep, dylint, panic-scan, policy-scan, test, deny, build, kani, mutants"
            ),
            Self::MissingLaneName => String::from("InputError: run-lane requires a lane name"),
            Self::ExtraArgument { command, value } => diagnostic_extra_arg(command, value),
            Self::MissingRuleId => String::from("InputError: explain requires a rule id"),
            Self::InvalidRuleId { value, reason } => diagnostic_rule_id(value, reason),
            Self::AggregateScopeRequired => diagnostic_aggregate_scope_required(),
            Self::InvalidWarnDays(value) => format!(
                "InputError: invalid --warn-days value '{value}'; expected non-negative integer"
            ),
            Self::MissingDiffReports => diagnostic_missing_diff(),
            Self::MissingStatsReport => String::from("InputError: stats requires <report.json>"),
            Self::MissingRequiredFlag(flag) => format!("InputError: missing required flag {flag}"),
            Self::InvalidDays(value) => diagnostic_invalid_days(value),
            Self::MissingFilterReport => String::from("InputError: filter requires <report.json>"),
            Self::MissingMergeReports => diagnostic_missing_merge(),
            Self::MissingBaselineAction => diagnostic_missing_baseline_action(),
            Self::UnknownBaselineAction(val) => diagnostic_unknown_baseline_action(val),
            Self::MissingBaselineArgs(spec) => diagnostic_missing_baseline_args(spec),
            Self::MissingVerifyReceiptReport => diagnostic_missing_verify_receipt(),
            Self::MissingTrendReports => diagnostic_missing_trend(),
        }
    }

    #[must_use]
    pub const fn is_help(&self) -> bool {
        matches!(self, Self::HelpRequested(_))
    }

    #[must_use]
    pub fn help_text(&self) -> Option<&str> {
        match self {
            Self::HelpRequested(text) => Some(text.as_str()),
            _ => None,
        }
    }

    #[must_use]
    pub const fn is_version(&self) -> bool {
        matches!(self, Self::VersionRequested(_))
    }

    #[must_use]
    pub fn version_text(&self) -> Option<&str> {
        match self {
            Self::VersionRequested(text) => Some(text.as_str()),
            _ => None,
        }
    }
}

fn diagnostic_non_utf8(value: &str) -> String {
    format!("InputError: argument is not valid UTF-8: {value}")
}

fn diagnostic_extra_arg(command: &str, value: &str) -> String {
    format!("InputError: unexpected argument '{value}' for {command}")
}

fn diagnostic_rule_id(value: &str, reason: &str) -> String {
    format!("InputError: invalid rule id '{value}': {reason}")
}

fn diagnostic_missing_merge() -> String {
    String::from("InputError: merge requires at least one <report.json>")
}

fn diagnostic_missing_baseline_action() -> String {
    String::from("InputError: baseline requires a subcommand: create, check, or ratchet")
}

fn diagnostic_unknown_baseline_action(value: &str) -> String {
    format!("InputError: unknown baseline subcommand '{value}'; expected create, check, or ratchet")
}

fn diagnostic_missing_baseline_args(spec: &str) -> String {
    format!("InputError: baseline {spec}")
}

fn diagnostic_missing_verify_receipt() -> String {
    String::from("InputError: verify-receipt requires <report.json>")
}

fn diagnostic_missing_trend() -> String {
    String::from("InputError: trend requires at least one <report.json>")
}

fn diagnostic_missing_diff() -> String {
    String::from("InputError: diff requires <baseline.json> <current.json>")
}

fn diagnostic_invalid_days(value: &str) -> String {
    format!("InputError: invalid --days value '{value}'; expected non-negative integer")
}

fn diagnostic_aggregate_scope_required() -> String {
    String::from("InputError: aggregate requires --scope <edit|prepush|release>")
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AggregateState {
    scope: Option<GateScope>,
    emit: EmitFormat,
    out: Option<PathBuf>,
}

impl Default for AggregateState {
    fn default() -> Self {
        Self { scope: None, emit: EmitFormat::Json, out: None }
    }
}
impl Default for CheckOptions {
    fn default() -> Self {
        Self { scope: GateScope::Edit, emit: EmitFormat::Json, out: None }
    }
}

impl Default for DoctorOptions {
    fn default() -> Self {
        Self { scope: GateScope::Edit, emit: EmitFormat::Human }
    }
}

#[must_use]
pub fn version_string() -> String {
    format!(
        "titania-check {version} (rev {sha}, workspace={workspace})",
        version = env!("CARGO_PKG_VERSION"),
        sha = crate::version::BUILD_GIT_SHA,
        workspace = crate::version::WORKSPACE_NAME,
    )
}

pub(crate) const USAGE: &str = "\
titania-check — Titania quality gate CLI

USAGE:
    titania-check [OPTIONS]                 Run scoped quality lanes via Moon (default: check).
    titania-check check [OPTIONS]           Run scoped quality lanes via Moon.
    titania-check run-lane <lane-name>      Run a single lane and write findings artifact.
    titania-check aggregate --scope <s> [OPTIONS]
                                            Read existing lane artifacts and emit a report.
    titania-check doctor [OPTIONS]          Report required tools and versions for a scope.
    titania-check explain <rule-id>         Print rule description and metadata.
    titania-check list-rules [OPTIONS]      List all catalog rules (supports --prefix, --source, --emit).
    titania-check policy-audit [OPTIONS]    Audit policy digest and expiring exceptions (--warn-days, --emit).
    titania-check diff <base> <curr> [OPTS] Compare two reports for regressions (--emit, --fail-on-regression).
    titania-check stats <report.json> [OPTS]
                                            Summarize findings by rule, lane, and file (--emit).
    titania-check init-exception [OPTIONS]  Generate a validated [[exceptions]] TOML entry (--rule, --path, --owner, --reason, --review, --days, --write).
    titania-check filter <report.json> [OPTS]
                                            Slice a report by --rule, --lane, --file, --effect, --emit, --out.
    titania-check merge <r1.json> <r2.json>... [OPTS]
                                            Merge sharded/multi-workspace reports (--emit, --out).
    titania-check prune-exceptions [OPTIONS]
                                            Remove expired entries from .titania/exceptions.toml (--write, --emit).
    titania-check baseline <create|check|ratchet> [OPTIONS]
                                            Create, check, or monotonically ratchet a BLAKE3 finding baseline.
    titania-check verify-receipt <report.json> [OPTIONS]
                                            Cryptographically and structurally verify a Pass QualityReceipt (--expect-policy-digest, --emit).
    titania-check trend <r1.json> <r2.json>... [OPTIONS]
                                            Analyze finding trends and persistence across an ordered series of reports (--emit).
    titania-check setup-hermetic            Create hermetic CARGO_HOME / RUSTUP_HOME symlinks.
    titania-check verify-production-proofs  Require fresh production proof for Titania.

OPTIONS:
    --scope <edit|prepush|release>          Gate scope (default: edit).
    --emit <json|sarif|github|junit|markdown|codeclimate|checkstyle|csv|html>
                                            Check/aggregate output (default: json); doctor/list-rules/policy-audit/stats accept json|human; diff accepts json|human|markdown.
    --out <path>                            Write report to file instead of stdout.
    --version, -V                           Print version and git SHA, then exit 0.

LANES (run-lane):
    fmt, compile, clippy, ast-grep, dylint, panic-scan, policy-scan,
    test, deny, build, kani, mutants

EXIT CODES:
    0  Pass
    1  Reject (code findings and/or gate failures)
    2  PolicyError
    3  InputError
    >=4 Internal error

See `titania-check explain <rule-id>` for rule details and v1-spec.md for the
full specification.";
