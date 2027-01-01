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
    Judge(JudgeOptions),
    JudgeWorker(JudgeWorkerOptions),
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
    Tiger(Vec<String>),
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JudgeOptions {
    pub base: String,
    pub head: String,
    pub scope: GateScope,
    pub approvals: Vec<String>,
    emit: EmitFormat,
    out: Option<PathBuf>,
}
impl JudgeOptions {
    #[must_use]
    pub const fn emit(&self) -> EmitFormat {
        self.emit
    }

    #[must_use]
    pub const fn out(&self) -> Option<&PathBuf> {
        self.out.as_ref()
    }
}

impl Default for JudgeOptions {
    fn default() -> Self {
        Self {
            base: String::new(),
            head: String::from("HEAD"),
            scope: GateScope::Release,
            approvals: Vec::new(),
            emit: EmitFormat::Json,
            out: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JudgeWorkerOptions {
    pub scope: GateScope,
    pub base_root: PathBuf,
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
    titania-check judge --base <commit> [--head <rev>] [--approve <rule>:<path>]... [OPTIONS]
                                            Check a commit in a private copy against a trusted
                                            commit. Trusts no file the change could have written.
                                            Default scope: release.
    titania-check doctor [OPTIONS]          Report required tools and versions for a scope.
    titania-check explain <rule-id>         Print rule description and metadata.
    titania-check tiger --staged | FILE.rs...   Check staged changes or strict files locally.
    titania-check setup-hermetic            Create hermetic CARGO_HOME / RUSTUP_HOME symlinks.
    titania-check verify-production-proofs  Require fresh production proof for Titania.

RULES AND POLICY:
    titania-check list-rules [OPTIONS]      List catalog rules (--prefix <id>, --source <tool>).
    titania-check policy-audit [OPTIONS]    Print the policy digest and expiring exceptions
                                            (--warn-days <n>, default 14).
    titania-check init-exception --rule <id> --path <file> --owner <who> --reason <why>
                                 --review <ref> [--days <n>] [--write]
                                            Print a validated [[exceptions]] entry expiring in
                                            --days (default 30); --write appends it to the
                                            exceptions file.
    titania-check prune-exceptions [--write] [OPTIONS]
                                            List expired entries in
                                            .titania/profiles/strict-ai/exceptions.toml;
                                            --write removes them from that file.

REPORTS:
    titania-check diff <base.json> <curr.json> [--fail-on-regression] [OPTIONS]
                                            Compare two reports; --fail-on-regression exits 1
                                            on added findings or gate failures.
    titania-check stats <report.json> [OPTIONS]
                                            Count findings by rule, lane, and file.
    titania-check filter <report.json> [OPTIONS]
                                            Keep findings matching --rule <prefix>, --lane,
                                            --file <prefix>, and --effect.
    titania-check merge <report.json>... [OPTIONS]
                                            Merge reports: worst variant wins, findings are
                                            de-duplicated.
    titania-check trend <report.json>... [OPTIONS]
                                            Track finding counts across an ordered series.
    titania-check baseline create <report.json> [--out <path>]
                                            Write a digest-sealed baseline of the findings.
    titania-check baseline check <baseline.json> <report.json> [--fail-on-new] [OPTIONS]
                                            Emit only findings absent from the baseline;
                                            --fail-on-new exits 1 when any remain.
    titania-check baseline ratchet <baseline.json> <report.json> [--out <path>]
                                            Drop baseline entries the report no longer has.
    titania-check verify-receipt <report.json> [OPTIONS]
                                            Check a Pass receipt: digests, clean lanes, and
                                            the scope's lane set; --expect-policy-digest,
                                            --expect-source-digest, --expect-toolchain-digest
                                            pin digests (exit 1 when invalid).

OPTIONS:
    --scope <edit|prepush|release>          Gate scope (default: edit).
    --emit <format>                         Output format. Report formats: json, sarif, github,
                                            junit, markdown, codeclimate, checkstyle, csv, html
                                            for check, aggregate (default json), filter, merge,
                                            baseline check (default json).
                                            json|human: doctor, list-rules, policy-audit, stats,
                                            prune-exceptions, verify-receipt (default human).
                                            json|human|markdown: diff, trend (default human).
    --out <path>                            Write output to a file instead of stdout.
    --version, -V                           Print version and git SHA, then exit 0.

FILES:
    .titania/profiles/strict-ai/policy.toml      strict-ai policy profile (v1-spec §9.7).
    .titania/profiles/strict-ai/exceptions.toml  Policy exceptions file (v1-spec §9.8).
    .titania/out/<scope>/<lane>.json             Lane artifacts read by aggregate.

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

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use titania_core::Lane;

    use super::{Cli, CliError, Command, EmitFormat, version_string};

    fn parse(args: &[&str]) -> Result<Cli, CliError> {
        Cli::parse_from_os(args.iter().map(OsString::from))
    }

    #[test]
    fn unknown_flags_are_rejected_by_every_subcommand() {
        let cases: [&[&str]; 6] = [
            &["doctor", "--bogus"],
            &["stats", "--bogus"],
            &["init-exception", "--bogus"],
            &["filter", "--bogus"],
            &["baseline", "create", "--bogus"],
            &["verify-receipt", "--bogus"],
        ];
        for case in cases {
            assert_eq!(
                parse(case),
                Err(CliError::UnknownFlag(String::from("--bogus"))),
                "{case:?}"
            );
        }
    }

    #[test]
    fn list_rules_rejects_unknown_flags_as_flags() {
        assert_eq!(
            parse(&["list-rules", "--bogus"]),
            Err(CliError::UnknownFlag(String::from("--bogus")))
        );
    }

    #[test]
    fn merge_and_baseline_check_reject_unknown_flags_as_flags() {
        for case in [&["merge", "--bogus"][..], &["baseline", "check", "--bogus"][..]] {
            assert_eq!(
                parse(case),
                Err(CliError::UnknownFlag(String::from("--bogus"))),
                "{case:?}"
            );
        }
    }

    #[test]
    fn ratchet_and_trend_reject_unknown_flags_as_flags() {
        for case in [&["baseline", "ratchet", "--bogus"][..], &["trend", "--bogus"][..]] {
            assert_eq!(
                parse(case),
                Err(CliError::UnknownFlag(String::from("--bogus"))),
                "{case:?}"
            );
        }
    }

    #[test]
    fn init_exception_defaults_to_thirty_days() {
        let parsed = parse(&[
            "init-exception",
            "--rule",
            "FUNC_LOOPS_FOR",
            "--path",
            "src/lib.rs",
            "--owner",
            "lprior",
            "--reason",
            "legacy",
            "--review",
            "2027-01-01",
        ])
        .expect("init-exception parses");
        let Command::InitException(options) = parsed.command else {
            panic!("expected the init-exception command");
        };
        assert_eq!(options.days, 30);
    }

    #[test]
    fn filter_keeps_the_out_path() {
        let parsed =
            parse(&["filter", "report.json", "--out", "kept.json"]).expect("filter parses");
        let Command::Filter(options) = parsed.command else {
            panic!("expected the filter command");
        };
        assert_eq!(options.out(), Some(&std::path::PathBuf::from("kept.json")));
    }

    #[test]
    fn run_lane_accepts_the_late_lanes() {
        let cases = [
            ("deny", Lane::Deny),
            ("build", Lane::Build),
            ("kani", Lane::Kani),
            ("mutants", Lane::Mutants),
        ];
        for (name, lane) in cases {
            assert_eq!(parse(&["run-lane", name]), Ok(Cli { command: Command::RunLane { lane } }));
        }
    }

    #[test]
    fn help_text_is_present_only_for_help() {
        let help = parse(&["--help"]).expect_err("help is reported as an error");
        assert!(help.help_text().is_some_and(|text| !text.is_empty()));
        let unknown = parse(&["doctor", "--bogus"]).expect_err("unknown flag fails");
        assert_eq!(unknown.help_text(), None);
    }

    #[test]
    fn diff_accepts_human_emit() {
        let parsed = parse(&["diff", "a.json", "b.json", "--emit", "human"]).expect("diff parses");
        match parsed.command {
            Command::Diff(options) => assert_eq!(options.emit(), EmitFormat::Human),
            other => panic!("expected diff, got {other:?}"),
        }
    }

    #[test]
    fn baseline_without_action_names_the_subcommands() {
        let error = parse(&["baseline"]).expect_err("baseline needs an action");
        assert_eq!(
            error.diagnostic(),
            "InputError: baseline requires a subcommand: create, check, or ratchet"
        );
    }

    #[test]
    fn version_string_names_the_binary_and_version() {
        let version = version_string();
        assert!(version.starts_with(&format!("titania-check {} (rev ", env!("CARGO_PKG_VERSION"))));
        assert!(version.contains(", workspace="));
    }

    #[test]
    fn version_flag_is_reported_as_a_version_request() {
        let version = parse(&["--version"]).expect_err("version request");
        assert!(version.is_version());
        let unknown = parse(&["doctor", "--bogus"]).expect_err("unknown flag");
        assert!(!unknown.is_version());
    }

    #[test]
    fn verify_receipt_without_a_report_names_the_missing_argument() {
        let error = parse(&["verify-receipt"]).expect_err("missing report");
        assert_eq!(error.diagnostic(), "InputError: verify-receipt requires <report.json>");
    }

    #[test]
    fn only_a_version_request_carries_version_text() {
        let version = parse(&["--version"]).expect_err("version request");
        assert!(version.version_text().is_some_and(|text| text.starts_with("titania-check ")));
        let unknown = parse(&["doctor", "--bogus"]).expect_err("unknown flag");
        assert_eq!(unknown.version_text(), None);
    }
}
