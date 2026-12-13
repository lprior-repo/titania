use std::{ffi::OsString, path::PathBuf};

use titania_core::{GateScope, Lane};

use super::{
    AggregateOptions, AggregateState, BaselineAction, BaselineOptions, CheckOptions, Cli, CliError,
    Command, DiffOptions, DoctorOptions, EmitFormat, FilterOptions, InitExceptionOptions,
    ListRulesOptions, MergeOptions, PolicyAuditOptions, PruneExceptionsOptions, StatsOptions,
    TrendOptions, USAGE, ValueTail, VerifyReceiptOptions,
};

pub(super) fn parse_from_os<I>(args: I) -> Result<Cli, CliError>
where
    I: IntoIterator<Item = OsString>,
{
    collect_utf8(args).and_then(|strings| parse_command(&strings))
}

fn collect_utf8<I: IntoIterator<Item = OsString>>(args: I) -> Result<Vec<String>, CliError> {
    args.into_iter()
        .map(|arg| {
            arg.into_string().map_err(|error| CliError::NonUtf8Argument(format!("{error:?}")))
        })
        .collect()
}

fn parse_command(args: &[String]) -> Result<Cli, CliError> {
    let Some((head, tail)) = args.split_first() else {
        return Ok(Cli { command: Command::Check(CheckOptions::default()) });
    };
    if is_top_level_help(head) {
        return help_request();
    }
    if is_top_level_version(head) {
        return version_request();
    }
    parse_subcommand(head, tail, args)
}

fn parse_subcommand(head: &str, tail: &[String], full_args: &[String]) -> Result<Cli, CliError> {
    match head {
        "check" => parse_check(tail),
        "run-lane" => parse_run_lane(tail),
        "aggregate" => parse_aggregate(tail),
        "doctor" => parse_doctor(tail),
        "explain" => parse_explain(tail),
        "list-rules" => parse_list_rules(tail),
        "policy-audit" => parse_policy_audit(tail),
        "diff" => parse_diff(tail),
        "stats" => parse_stats(tail),
        "init-exception" => parse_init_exception(tail),
        "filter" => parse_filter(tail),
        "merge" => parse_merge(tail),
        "prune-exceptions" => parse_prune_exceptions(tail),
        "baseline" => parse_baseline(tail),
        "verify-receipt" => parse_verify_receipt(tail),
        "trend" => parse_trend(tail),
        "setup-hermetic" => parse_no_args("setup-hermetic", Command::SetupHermetic, tail),
        "verify-production-proofs" => {
            parse_no_args("verify-production-proofs", Command::VerifyProductionProofs, tail)
        }
        candidate if candidate.starts_with('-') => parse_check(full_args),
        _ => Err(CliError::UnknownSubcommand(head.to_owned())),
    }
}

fn is_top_level_help(token: &str) -> bool {
    matches!(token, "--help" | "-h" | "help")
}

fn is_help_flag(token: &str) -> bool {
    matches!(token, "--help" | "-h")
}

fn help_request() -> Result<Cli, CliError> {
    Err(help_request_error())
}

fn help_request_error() -> CliError {
    CliError::HelpRequested(String::from(USAGE))
}

fn is_top_level_version(token: &str) -> bool {
    matches!(token, "--version" | "-V")
}

fn version_request_error() -> CliError {
    CliError::VersionRequested(super::version_string())
}

fn version_request() -> Result<Cli, CliError> {
    Err(version_request_error())
}

fn parse_check(args: &[String]) -> Result<Cli, CliError> {
    let options = parse_check_options(args, CheckOptions::default())?;
    Ok(Cli { command: Command::Check(options) })
}

fn parse_check_options(args: &[String], options: CheckOptions) -> Result<CheckOptions, CliError> {
    match args.split_first() {
        None => Ok(options),
        Some((flag, _)) if is_help_flag(flag) => Err(help_request_error()),
        Some((flag, tail)) if flag == "--scope" => parse_check_scope(tail, options),
        Some((flag, tail)) if flag == "--emit" => parse_check_emit(tail, options),
        Some((flag, tail)) if flag == "--out" => parse_check_out(tail, &options),
        Some((flag, _)) if flag.starts_with('-') => Err(CliError::UnknownFlag(flag.clone())),
        Some((value, _)) => Err(CliError::UnknownSubcommand(value.clone())),
    }
}

fn parse_check_scope(args: &[String], options: CheckOptions) -> Result<CheckOptions, CliError> {
    let (value, rest) = take_value("--scope", args)?;
    let scope = parse_scope(value)?;
    parse_check_options(rest, CheckOptions { scope, emit: options.emit, out: options.out })
}

fn parse_check_emit(args: &[String], options: CheckOptions) -> Result<CheckOptions, CliError> {
    let (value, rest) = take_value("--emit", args)?;
    let emit = parse_primary_emit(value)?;
    parse_check_options(rest, CheckOptions { scope: options.scope, emit, out: options.out })
}

fn parse_check_out(args: &[String], options: &CheckOptions) -> Result<CheckOptions, CliError> {
    let (value, rest) = take_value("--out", args)?;
    parse_check_options(
        rest,
        CheckOptions { scope: options.scope, emit: options.emit, out: Some(PathBuf::from(value)) },
    )
}

fn parse_aggregate(args: &[String]) -> Result<Cli, CliError> {
    let state = parse_aggregate_options(args, AggregateState::default())?;
    match state.scope {
        Some(scope) => Ok(Cli {
            command: Command::Aggregate(AggregateOptions {
                scope,
                emit: state.emit,
                out: state.out,
            }),
        }),
        None => Err(CliError::AggregateScopeRequired),
    }
}

fn parse_aggregate_options(
    args: &[String],
    state: AggregateState,
) -> Result<AggregateState, CliError> {
    match args.split_first() {
        None => Ok(state),
        Some((flag, _)) if is_help_flag(flag) => Err(help_request_error()),
        Some((flag, tail)) if flag == "--scope" => parse_aggregate_scope(tail, state),
        Some((flag, tail)) if flag == "--emit" => parse_aggregate_emit(tail, state),
        Some((flag, tail)) if flag == "--out" => parse_aggregate_out(tail, &state),
        Some((flag, _)) if flag.starts_with('-') => Err(CliError::UnknownFlag(flag.clone())),
        Some((value, _)) => {
            Err(CliError::ExtraArgument { command: "aggregate", value: value.clone() })
        }
    }
}

fn parse_aggregate_scope(
    args: &[String],
    state: AggregateState,
) -> Result<AggregateState, CliError> {
    let (value, rest) = take_value("--scope", args)?;
    let scope = parse_scope(value)?;
    parse_aggregate_options(
        rest,
        AggregateState { scope: Some(scope), emit: state.emit, out: state.out },
    )
}

fn parse_aggregate_emit(
    args: &[String],
    state: AggregateState,
) -> Result<AggregateState, CliError> {
    let (value, rest) = take_value("--emit", args)?;
    let emit = parse_primary_emit(value)?;
    parse_aggregate_options(rest, AggregateState { scope: state.scope, emit, out: state.out })
}

fn parse_aggregate_out(
    args: &[String],
    state: &AggregateState,
) -> Result<AggregateState, CliError> {
    let (value, rest) = take_value("--out", args)?;
    parse_aggregate_options(
        rest,
        AggregateState { scope: state.scope, emit: state.emit, out: Some(PathBuf::from(value)) },
    )
}

fn parse_doctor(args: &[String]) -> Result<Cli, CliError> {
    let options = parse_doctor_options(args, DoctorOptions::default())?;
    Ok(Cli { command: Command::Doctor(options) })
}

fn parse_doctor_options(
    args: &[String],
    options: DoctorOptions,
) -> Result<DoctorOptions, CliError> {
    match args.split_first() {
        None => Ok(options),
        Some((flag, _)) if is_help_flag(flag) => Err(help_request_error()),
        Some((flag, tail)) if flag == "--scope" => parse_doctor_scope(tail, options),
        Some((flag, tail)) if flag == "--emit" => parse_doctor_emit(tail, options),
        Some((flag, _)) if flag.starts_with('-') => Err(CliError::UnknownFlag(flag.clone())),
        Some((value, _)) => {
            Err(CliError::ExtraArgument { command: "doctor", value: value.clone() })
        }
    }
}

fn parse_doctor_scope(args: &[String], options: DoctorOptions) -> Result<DoctorOptions, CliError> {
    let (value, rest) = take_value("--scope", args)?;
    let scope = parse_scope(value)?;
    parse_doctor_options(rest, DoctorOptions { scope, emit: options.emit })
}

fn parse_doctor_emit(args: &[String], options: DoctorOptions) -> Result<DoctorOptions, CliError> {
    let (value, rest) = take_value("--emit", args)?;
    let emit = parse_emit(value)?;
    parse_doctor_options(rest, DoctorOptions { scope: options.scope, emit })
}

fn parse_explain(args: &[String]) -> Result<Cli, CliError> {
    if args.is_empty() {
        return Err(CliError::MissingRuleId);
    }
    let first = args.first().ok_or(CliError::MissingRuleId)?;
    if is_help_flag(first) {
        return help_request();
    }
    let rest: &[String] = match args.get(1..) {
        Some(s) => s,
        None => &[],
    };
    if !rest.is_empty() {
        return extra_arg("explain", rest);
    }
    Ok(Cli { command: Command::Explain { rule_id: first.to_owned() } })
}

fn parse_no_args(name: &'static str, command: Command, args: &[String]) -> Result<Cli, CliError> {
    match args.split_first() {
        None => Ok(Cli { command }),
        Some((flag, _)) if is_help_flag(flag) => help_request(),
        Some(_) => extra_arg(name, args),
    }
}

fn parse_run_lane(args: &[String]) -> Result<Cli, CliError> {
    match args.split_first() {
        None => Err(CliError::MissingLaneName),
        Some((flag, _)) if is_help_flag(flag) => help_request(),
        Some((lane, [])) => parse_lane(lane).map(|lane| Cli { command: Command::RunLane { lane } }),
        Some((_, tail)) => extra_arg("run-lane", tail),
    }
}

fn extra_arg(command: &'static str, args: &[String]) -> Result<Cli, CliError> {
    match args.split_first() {
        Some((value, _)) => Err(CliError::ExtraArgument { command, value: value.clone() }),
        None => Err(CliError::MissingValue(command)),
    }
}

fn parse_scope(value: &str) -> Result<GateScope, CliError> {
    value.parse::<GateScope>().map_err(|_err| CliError::UnknownScope(value.to_owned()))
}

fn parse_emit(value: &str) -> Result<EmitFormat, CliError> {
    match value {
        "human" => Ok(EmitFormat::Human),
        "json" => Ok(EmitFormat::Json),
        _ => Err(CliError::UnknownEmit(value.to_owned())),
    }
}
fn parse_primary_emit(value: &str) -> Result<EmitFormat, CliError> {
    match value {
        "json" => Ok(EmitFormat::Json),
        "sarif" => Ok(EmitFormat::Sarif),
        "github" => Ok(EmitFormat::Github),
        "junit" => Ok(EmitFormat::Junit),
        "markdown" => Ok(EmitFormat::Markdown),
        "codeclimate" => Ok(EmitFormat::CodeClimate),
        "checkstyle" => Ok(EmitFormat::Checkstyle),
        "csv" => Ok(EmitFormat::Csv),
        "html" => Ok(EmitFormat::Html),
        _ => Err(CliError::UnknownEmit(value.to_owned())),
    }
}

fn parse_lane(value: &str) -> Result<Lane, CliError> {
    match value {
        "fmt" => Ok(Lane::Fmt),
        "compile" => Ok(Lane::Compile),
        "clippy" => Ok(Lane::Clippy),
        "ast-grep" => Ok(Lane::AstGrep),
        "dylint" => Ok(Lane::Dylint),
        "panic-scan" => Ok(Lane::PanicScan),
        "policy-scan" => Ok(Lane::PolicyScan),
        "test" => Ok(Lane::Test),
        "deny" => Ok(Lane::Deny),
        "build" => Ok(Lane::Build),
        "kani" => Ok(Lane::Kani),
        "mutants" => Ok(Lane::Mutants),
        _ => Err(CliError::UnknownLane(value.to_owned())),
    }
}

fn take_value<'a>(flag: &'static str, args: &'a [String]) -> Result<ValueTail<'a>, CliError> {
    args.split_first()
        .map(|(value, rest)| (value.as_str(), rest))
        .ok_or(CliError::MissingValue(flag))
}

fn parse_list_rules(args: &[String]) -> Result<Cli, CliError> {
    let options = parse_list_rules_options(args, ListRulesOptions::default())?;
    Ok(Cli { command: Command::ListRules(options) })
}

fn parse_list_rules_options(
    args: &[String],
    options: ListRulesOptions,
) -> Result<ListRulesOptions, CliError> {
    match args.split_first() {
        None => Ok(options),
        Some((flag, _)) if is_help_flag(flag) => Err(help_request_error()),
        Some((flag, tail)) if flag == "--emit" => parse_list_rules_emit(tail, options),
        Some((flag, tail)) if flag == "--prefix" => parse_list_rules_prefix(tail, options),
        Some((flag, tail)) if flag == "--source" => parse_list_rules_source(tail, options),
        Some((flag, _)) if flag.starts_with('-') => Err(CliError::UnknownFlag(flag.clone())),
        Some((value, _)) => {
            Err(CliError::ExtraArgument { command: "list-rules", value: value.clone() })
        }
    }
}

fn parse_list_rules_emit(
    args: &[String],
    options: ListRulesOptions,
) -> Result<ListRulesOptions, CliError> {
    let (value, rest) = take_value("--emit", args)?;
    let emit = parse_emit(value)?;
    parse_list_rules_options(
        rest,
        ListRulesOptions { prefix: options.prefix, source: options.source, emit },
    )
}

fn parse_list_rules_prefix(
    args: &[String],
    options: ListRulesOptions,
) -> Result<ListRulesOptions, CliError> {
    let (value, rest) = take_value("--prefix", args)?;
    parse_list_rules_options(
        rest,
        ListRulesOptions {
            prefix: Some(value.to_owned()),
            source: options.source,
            emit: options.emit,
        },
    )
}

fn parse_list_rules_source(
    args: &[String],
    options: ListRulesOptions,
) -> Result<ListRulesOptions, CliError> {
    let (value, rest) = take_value("--source", args)?;
    parse_list_rules_options(
        rest,
        ListRulesOptions {
            prefix: options.prefix,
            source: Some(value.to_owned()),
            emit: options.emit,
        },
    )
}

fn parse_policy_audit(args: &[String]) -> Result<Cli, CliError> {
    let options = parse_policy_audit_options(args, PolicyAuditOptions::default())?;
    Ok(Cli { command: Command::PolicyAudit(options) })
}

fn parse_policy_audit_options(
    args: &[String],
    options: PolicyAuditOptions,
) -> Result<PolicyAuditOptions, CliError> {
    match args.split_first() {
        None => Ok(options),
        Some((flag, _)) if is_help_flag(flag) => Err(help_request_error()),
        Some((flag, tail)) if flag == "--emit" => parse_policy_audit_emit(tail, options),
        Some((flag, tail)) if flag == "--warn-days" => parse_policy_audit_warn_days(tail, options),
        Some((flag, _)) if flag.starts_with('-') => Err(CliError::UnknownFlag(flag.clone())),
        Some((value, _)) => {
            Err(CliError::ExtraArgument { command: "policy-audit", value: value.clone() })
        }
    }
}

fn parse_policy_audit_emit(
    args: &[String],
    options: PolicyAuditOptions,
) -> Result<PolicyAuditOptions, CliError> {
    let (value, rest) = take_value("--emit", args)?;
    let emit = parse_emit(value)?;
    parse_policy_audit_options(rest, PolicyAuditOptions { warn_days: options.warn_days, emit })
}

fn parse_policy_audit_warn_days(
    args: &[String],
    options: PolicyAuditOptions,
) -> Result<PolicyAuditOptions, CliError> {
    let (value, rest) = take_value("--warn-days", args)?;
    let warn_days =
        value.parse::<u32>().map_err(|_parse_err| CliError::InvalidWarnDays(value.to_owned()))?;
    parse_policy_audit_options(rest, PolicyAuditOptions { warn_days, emit: options.emit })
}

struct DiffDraft {
    positionals: Vec<PathBuf>,
    emit: EmitFormat,
    fail_on_regression: bool,
}

fn parse_diff(args: &[String]) -> Result<Cli, CliError> {
    let draft =
        DiffDraft { positionals: Vec::new(), emit: EmitFormat::Human, fail_on_regression: false };
    let final_draft = parse_diff_step(args, draft)?;
    build_diff_command(final_draft)
}

fn parse_diff_step(args: &[String], mut draft: DiffDraft) -> Result<DiffDraft, CliError> {
    let Some((head, tail)) = args.split_first() else {
        return Ok(draft);
    };
    let next = apply_diff_token(head, tail, &mut draft)?;
    parse_diff_step(next, draft)
}

fn apply_diff_token<'a>(
    head: &str,
    tail: &'a [String],
    draft: &mut DiffDraft,
) -> Result<&'a [String], CliError> {
    match head {
        flag if is_help_flag(flag) => Err(help_request_error()),
        "--emit" => apply_diff_emit(tail, draft),
        "--fail-on-regression" => {
            draft.fail_on_regression = true;
            Ok(tail)
        }
        flag if flag.starts_with('-') => Err(CliError::UnknownFlag(flag.to_owned())),
        value => {
            draft.positionals.push(PathBuf::from(value));
            Ok(tail)
        }
    }
}

fn apply_diff_emit<'a>(
    tail: &'a [String],
    draft: &mut DiffDraft,
) -> Result<&'a [String], CliError> {
    let (value, next) = take_value("--emit", tail)?;
    draft.emit = parse_diff_emit(value)?;
    Ok(next)
}

fn build_diff_command(draft: DiffDraft) -> Result<Cli, CliError> {
    let mut iter = draft.positionals.into_iter();
    let Some(baseline) = iter.next() else {
        return Err(CliError::MissingDiffReports);
    };
    let Some(current) = iter.next() else {
        return Err(CliError::MissingDiffReports);
    };
    if let Some(extra) = iter.next() {
        return Err(CliError::ExtraArgument {
            command: "diff",
            value: extra.to_string_lossy().into_owned(),
        });
    }
    Ok(Cli {
        command: Command::Diff(DiffOptions {
            baseline,
            current,
            fail_on_regression: draft.fail_on_regression,
            emit: draft.emit,
        }),
    })
}

fn parse_diff_emit(value: &str) -> Result<EmitFormat, CliError> {
    match value {
        "human" => Ok(EmitFormat::Human),
        "json" => Ok(EmitFormat::Json),
        "markdown" => Ok(EmitFormat::Markdown),
        _ => Err(CliError::UnknownEmit(value.to_owned())),
    }
}

struct StatsDraft {
    report: Option<PathBuf>,
    emit: EmitFormat,
}

fn parse_stats(args: &[String]) -> Result<Cli, CliError> {
    let draft = parse_stats_step(args, StatsDraft { report: None, emit: EmitFormat::Human })?;
    let Some(report) = draft.report else {
        return Err(CliError::MissingStatsReport);
    };
    Ok(Cli { command: Command::Stats(StatsOptions { report, emit: draft.emit }) })
}

fn parse_stats_step(args: &[String], mut draft: StatsDraft) -> Result<StatsDraft, CliError> {
    let Some((head, tail)) = args.split_first() else {
        return Ok(draft);
    };
    let next = apply_stats_token(head, tail, &mut draft)?;
    parse_stats_step(next, draft)
}

fn apply_stats_token<'a>(
    head: &str,
    tail: &'a [String],
    draft: &mut StatsDraft,
) -> Result<&'a [String], CliError> {
    match head {
        flag if is_help_flag(flag) => Err(help_request_error()),
        "--emit" => apply_stats_emit(tail, draft),
        flag if flag.starts_with('-') => Err(CliError::UnknownFlag(flag.to_owned())),
        value => apply_stats_report(value, tail, draft),
    }
}

fn apply_stats_emit<'a>(
    tail: &'a [String],
    draft: &mut StatsDraft,
) -> Result<&'a [String], CliError> {
    let (value, next) = take_value("--emit", tail)?;
    draft.emit = parse_emit(value)?;
    Ok(next)
}

fn apply_stats_report<'a>(
    value: &str,
    tail: &'a [String],
    draft: &mut StatsDraft,
) -> Result<&'a [String], CliError> {
    if draft.report.is_some() {
        return Err(CliError::ExtraArgument { command: "stats", value: value.to_owned() });
    }
    draft.report = Some(PathBuf::from(value));
    Ok(tail)
}

#[derive(Default)]
struct InitExceptionDraft {
    rule_id: Option<String>,
    path: Option<String>,
    owner: Option<String>,
    reason: Option<String>,
    review: Option<String>,
    days: u32,
    write: bool,
}

fn parse_init_exception(args: &[String]) -> Result<Cli, CliError> {
    let initial = InitExceptionDraft { days: 30, ..InitExceptionDraft::default() };
    let draft = parse_init_exception_step(args, initial)?;
    finalize_init_exception(draft)
}

fn parse_init_exception_step(
    args: &[String],
    mut draft: InitExceptionDraft,
) -> Result<InitExceptionDraft, CliError> {
    let Some((head, tail)) = args.split_first() else {
        return Ok(draft);
    };
    let next = apply_init_exception_flag(head, tail, &mut draft)?;
    parse_init_exception_step(next, draft)
}

fn apply_init_exception_flag<'a>(
    head: &str,
    tail: &'a [String],
    draft: &mut InitExceptionDraft,
) -> Result<&'a [String], CliError> {
    match head {
        flag if is_help_flag(flag) => Err(help_request_error()),
        "--rule" => take_into("--rule", tail, &mut draft.rule_id),
        "--path" => take_into("--path", tail, &mut draft.path),
        "--owner" => take_into("--owner", tail, &mut draft.owner),
        "--reason" => take_into("--reason", tail, &mut draft.reason),
        "--review" => take_into("--review", tail, &mut draft.review),
        "--days" => take_days(tail, draft),
        "--write" => {
            draft.write = true;
            Ok(tail)
        }
        other if other.starts_with('-') => Err(CliError::UnknownFlag(other.to_owned())),
        other => {
            Err(CliError::ExtraArgument { command: "init-exception", value: other.to_owned() })
        }
    }
}

fn take_into<'a>(
    flag: &'static str,
    tail: &'a [String],
    slot: &mut Option<String>,
) -> Result<&'a [String], CliError> {
    let (val, next) = take_value(flag, tail)?;
    *slot = Some(val.to_owned());
    Ok(next)
}

fn take_days<'a>(
    tail: &'a [String],
    draft: &mut InitExceptionDraft,
) -> Result<&'a [String], CliError> {
    let (val, next) = take_value("--days", tail)?;
    draft.days = val.parse::<u32>().map_err(|_err| CliError::InvalidDays(val.to_owned()))?;
    Ok(next)
}

fn finalize_init_exception(draft: InitExceptionDraft) -> Result<Cli, CliError> {
    let rule_id = draft.rule_id.ok_or(CliError::MissingRequiredFlag("--rule"))?;
    let path = draft.path.ok_or(CliError::MissingRequiredFlag("--path"))?;
    let owner = draft.owner.ok_or(CliError::MissingRequiredFlag("--owner"))?;
    let reason = draft.reason.ok_or(CliError::MissingRequiredFlag("--reason"))?;
    let review = draft.review.ok_or(CliError::MissingRequiredFlag("--review"))?;
    Ok(Cli {
        command: Command::InitException(InitExceptionOptions {
            rule_id,
            path,
            owner,
            reason,
            review,
            days: draft.days,
            write: draft.write,
        }),
    })
}

struct FilterDraft {
    report: Option<PathBuf>,
    rule: Option<String>,
    lane: Option<String>,
    file_prefix: Option<String>,
    effect: Option<String>,
    emit: EmitFormat,
    out: Option<PathBuf>,
}

fn parse_filter(args: &[String]) -> Result<Cli, CliError> {
    let initial = FilterDraft {
        report: None,
        rule: None,
        lane: None,
        file_prefix: None,
        effect: None,
        emit: EmitFormat::Json,
        out: None,
    };
    let draft = parse_filter_step(args, initial)?;
    let Some(report) = draft.report else {
        return Err(CliError::MissingFilterReport);
    };
    Ok(Cli {
        command: Command::Filter(FilterOptions {
            report,
            rule: draft.rule,
            lane: draft.lane,
            file_prefix: draft.file_prefix,
            effect: draft.effect,
            emit: draft.emit,
            out: draft.out,
        }),
    })
}

fn parse_filter_step(args: &[String], mut draft: FilterDraft) -> Result<FilterDraft, CliError> {
    let Some((head, tail)) = args.split_first() else {
        return Ok(draft);
    };
    let next = apply_filter_token(head, tail, &mut draft)?;
    parse_filter_step(next, draft)
}

fn apply_filter_token<'a>(
    head: &str,
    tail: &'a [String],
    draft: &mut FilterDraft,
) -> Result<&'a [String], CliError> {
    match head {
        flag if is_help_flag(flag) => Err(help_request_error()),
        "--rule" => take_into("--rule", tail, &mut draft.rule),
        "--lane" => take_into("--lane", tail, &mut draft.lane),
        "--file" => take_into("--file", tail, &mut draft.file_prefix),
        "--effect" => take_into("--effect", tail, &mut draft.effect),
        "--emit" => apply_filter_emit(tail, draft),
        "--out" => apply_filter_out(tail, draft),
        flag if flag.starts_with('-') => Err(CliError::UnknownFlag(flag.to_owned())),
        value => apply_filter_report(value, tail, draft),
    }
}

fn apply_filter_emit<'a>(
    tail: &'a [String],
    draft: &mut FilterDraft,
) -> Result<&'a [String], CliError> {
    let (val, next) = take_value("--emit", tail)?;
    draft.emit = parse_primary_emit(val)?;
    Ok(next)
}

fn apply_filter_out<'a>(
    tail: &'a [String],
    draft: &mut FilterDraft,
) -> Result<&'a [String], CliError> {
    let (val, next) = take_value("--out", tail)?;
    draft.out = Some(PathBuf::from(val));
    Ok(next)
}

fn apply_filter_report<'a>(
    value: &str,
    tail: &'a [String],
    draft: &mut FilterDraft,
) -> Result<&'a [String], CliError> {
    if draft.report.is_some() {
        return Err(CliError::ExtraArgument { command: "filter", value: value.to_owned() });
    }
    draft.report = Some(PathBuf::from(value));
    Ok(tail)
}

struct MergeDraft {
    reports: Vec<PathBuf>,
    emit: EmitFormat,
    out: Option<PathBuf>,
}

fn parse_merge(args: &[String]) -> Result<Cli, CliError> {
    let initial = MergeDraft { reports: Vec::new(), emit: EmitFormat::Json, out: None };
    let draft = parse_merge_step(args, initial)?;
    if draft.reports.is_empty() {
        return Err(CliError::MissingMergeReports);
    }
    Ok(Cli {
        command: Command::Merge(MergeOptions {
            reports: draft.reports,
            emit: draft.emit,
            out: draft.out,
        }),
    })
}

fn parse_merge_step(args: &[String], mut draft: MergeDraft) -> Result<MergeDraft, CliError> {
    let Some((head, tail)) = args.split_first() else {
        return Ok(draft);
    };
    let next = apply_merge_token(head, tail, &mut draft)?;
    parse_merge_step(next, draft)
}

fn apply_merge_token<'a>(
    head: &str,
    tail: &'a [String],
    draft: &mut MergeDraft,
) -> Result<&'a [String], CliError> {
    match head {
        flag if is_help_flag(flag) => Err(help_request_error()),
        "--emit" => apply_merge_emit(tail, draft),
        "--out" => apply_merge_out(tail, draft),
        flag if flag.starts_with('-') => Err(CliError::UnknownFlag(flag.to_owned())),
        value => {
            draft.reports.push(PathBuf::from(value));
            Ok(tail)
        }
    }
}

fn apply_merge_emit<'a>(
    tail: &'a [String],
    draft: &mut MergeDraft,
) -> Result<&'a [String], CliError> {
    let (val, next) = take_value("--emit", tail)?;
    draft.emit = parse_primary_emit(val)?;
    Ok(next)
}

fn apply_merge_out<'a>(
    tail: &'a [String],
    draft: &mut MergeDraft,
) -> Result<&'a [String], CliError> {
    let (val, next) = take_value("--out", tail)?;
    draft.out = Some(PathBuf::from(val));
    Ok(next)
}

fn parse_prune_exceptions(args: &[String]) -> Result<Cli, CliError> {
    let options = parse_prune_step(args, PruneExceptionsOptions::default())?;
    Ok(Cli { command: Command::PruneExceptions(options) })
}

fn parse_prune_step(
    args: &[String],
    options: PruneExceptionsOptions,
) -> Result<PruneExceptionsOptions, CliError> {
    match args.split_first() {
        None => Ok(options),
        Some((flag, _)) if is_help_flag(flag) => Err(help_request_error()),
        Some((flag, tail)) if flag == "--write" => {
            parse_prune_step(tail, PruneExceptionsOptions { write: true, emit: options.emit })
        }
        Some((flag, tail)) if flag == "--emit" => parse_prune_emit(tail, options),
        Some((flag, _)) if flag.starts_with('-') => Err(CliError::UnknownFlag(flag.clone())),
        Some((value, _)) => {
            Err(CliError::ExtraArgument { command: "prune-exceptions", value: value.clone() })
        }
    }
}

fn parse_prune_emit(
    args: &[String],
    options: PruneExceptionsOptions,
) -> Result<PruneExceptionsOptions, CliError> {
    let (val, rest) = take_value("--emit", args)?;
    let emit = parse_emit(val)?;
    parse_prune_step(rest, PruneExceptionsOptions { write: options.write, emit })
}

fn parse_baseline(args: &[String]) -> Result<Cli, CliError> {
    let Some((action, rest)) = args.split_first() else {
        return Err(CliError::MissingBaselineAction);
    };
    match action.as_str() {
        flag if is_help_flag(flag) => Err(help_request_error()),
        "create" => parse_baseline_create(rest),
        "check" => parse_baseline_check(rest),
        "ratchet" => parse_baseline_ratchet(rest),
        other => Err(CliError::UnknownBaselineAction(other.to_owned())),
    }
}

struct BaselineCreateDraft {
    report: Option<PathBuf>,
    out: Option<PathBuf>,
}

fn parse_baseline_create(args: &[String]) -> Result<Cli, CliError> {
    let draft = parse_baseline_create_step(args, BaselineCreateDraft { report: None, out: None })?;
    let Some(report) = draft.report else {
        return Err(CliError::MissingBaselineArgs("create requires <report.json>"));
    };
    Ok(Cli {
        command: Command::Baseline(BaselineOptions {
            action: BaselineAction::Create { report, out: draft.out },
        }),
    })
}

fn parse_baseline_create_step(
    args: &[String],
    mut draft: BaselineCreateDraft,
) -> Result<BaselineCreateDraft, CliError> {
    let Some((head, tail)) = args.split_first() else {
        return Ok(draft);
    };
    let next = apply_baseline_create_token(head, tail, &mut draft)?;
    parse_baseline_create_step(next, draft)
}

fn apply_baseline_create_token<'a>(
    head: &str,
    tail: &'a [String],
    draft: &mut BaselineCreateDraft,
) -> Result<&'a [String], CliError> {
    match head {
        flag if is_help_flag(flag) => Err(help_request_error()),
        "--out" => {
            let (val, next) = take_value("--out", tail)?;
            draft.out = Some(PathBuf::from(val));
            Ok(next)
        }
        flag if flag.starts_with('-') => Err(CliError::UnknownFlag(flag.to_owned())),
        value => apply_single_path(&mut draft.report, "baseline create", value, tail),
    }
}

fn apply_single_path<'a>(
    slot: &mut Option<PathBuf>,
    command: &'static str,
    value: &str,
    tail: &'a [String],
) -> Result<&'a [String], CliError> {
    if slot.is_some() {
        return Err(CliError::ExtraArgument { command, value: value.to_owned() });
    }
    *slot = Some(PathBuf::from(value));
    Ok(tail)
}

struct BaselineCheckDraft {
    positionals: Vec<PathBuf>,
    emit: EmitFormat,
    out: Option<PathBuf>,
    fail_on_new: bool,
}

fn parse_baseline_check(args: &[String]) -> Result<Cli, CliError> {
    let init = BaselineCheckDraft {
        positionals: Vec::new(),
        emit: EmitFormat::Json,
        out: None,
        fail_on_new: false,
    };
    let draft = parse_baseline_check_step(args, init)?;
    build_baseline_check_cli(draft)
}

fn build_baseline_check_cli(draft: BaselineCheckDraft) -> Result<Cli, CliError> {
    let mut iter = draft.positionals.into_iter();
    let Some(baseline) = iter.next() else {
        return Err(CliError::MissingBaselineArgs("check requires <baseline.json> <report.json>"));
    };
    let Some(report) = iter.next() else {
        return Err(CliError::MissingBaselineArgs("check requires <baseline.json> <report.json>"));
    };
    Ok(Cli {
        command: Command::Baseline(BaselineOptions {
            action: BaselineAction::Check {
                baseline,
                report,
                emit: draft.emit,
                out: draft.out,
                fail_on_new: draft.fail_on_new,
            },
        }),
    })
}

fn parse_baseline_check_step(
    args: &[String],
    mut draft: BaselineCheckDraft,
) -> Result<BaselineCheckDraft, CliError> {
    let Some((head, tail)) = args.split_first() else {
        return Ok(draft);
    };
    let next = apply_baseline_check_token(head, tail, &mut draft)?;
    parse_baseline_check_step(next, draft)
}

fn apply_baseline_check_token<'a>(
    head: &str,
    tail: &'a [String],
    draft: &mut BaselineCheckDraft,
) -> Result<&'a [String], CliError> {
    match head {
        flag if is_help_flag(flag) => Err(help_request_error()),
        "--emit" => apply_baseline_check_emit(tail, draft),
        "--out" => apply_baseline_check_out(tail, draft),
        "--fail-on-new" => {
            draft.fail_on_new = true;
            Ok(tail)
        }
        flag if flag.starts_with('-') => Err(CliError::UnknownFlag(flag.to_owned())),
        value => apply_two_paths(&mut draft.positionals, "baseline check", value, tail),
    }
}

fn apply_baseline_check_emit<'a>(
    tail: &'a [String],
    draft: &mut BaselineCheckDraft,
) -> Result<&'a [String], CliError> {
    let (val, next) = take_value("--emit", tail)?;
    draft.emit = parse_primary_emit(val)?;
    Ok(next)
}

fn apply_baseline_check_out<'a>(
    tail: &'a [String],
    draft: &mut BaselineCheckDraft,
) -> Result<&'a [String], CliError> {
    let (val, next) = take_value("--out", tail)?;
    draft.out = Some(PathBuf::from(val));
    Ok(next)
}

struct BaselineRatchetDraft {
    positionals: Vec<PathBuf>,
    out: Option<PathBuf>,
}

fn parse_baseline_ratchet(args: &[String]) -> Result<Cli, CliError> {
    let init = BaselineRatchetDraft { positionals: Vec::new(), out: None };
    let draft = parse_baseline_ratchet_step(args, init)?;
    build_baseline_ratchet_cli(draft)
}

fn build_baseline_ratchet_cli(draft: BaselineRatchetDraft) -> Result<Cli, CliError> {
    let mut iter = draft.positionals.into_iter();
    let Some(baseline) = iter.next() else {
        return Err(CliError::MissingBaselineArgs(
            "ratchet requires <baseline.json> <report.json>",
        ));
    };
    let Some(report) = iter.next() else {
        return Err(CliError::MissingBaselineArgs(
            "ratchet requires <baseline.json> <report.json>",
        ));
    };
    Ok(Cli {
        command: Command::Baseline(BaselineOptions {
            action: BaselineAction::Ratchet { baseline, report, out: draft.out },
        }),
    })
}

fn parse_baseline_ratchet_step(
    args: &[String],
    mut draft: BaselineRatchetDraft,
) -> Result<BaselineRatchetDraft, CliError> {
    let Some((head, tail)) = args.split_first() else {
        return Ok(draft);
    };
    let next = apply_baseline_ratchet_token(head, tail, &mut draft)?;
    parse_baseline_ratchet_step(next, draft)
}

fn apply_baseline_ratchet_token<'a>(
    head: &str,
    tail: &'a [String],
    draft: &mut BaselineRatchetDraft,
) -> Result<&'a [String], CliError> {
    match head {
        flag if is_help_flag(flag) => Err(help_request_error()),
        "--out" => {
            let (val, next) = take_value("--out", tail)?;
            draft.out = Some(PathBuf::from(val));
            Ok(next)
        }
        flag if flag.starts_with('-') => Err(CliError::UnknownFlag(flag.to_owned())),
        value => apply_two_paths(&mut draft.positionals, "baseline ratchet", value, tail),
    }
}

fn apply_two_paths<'a>(
    positionals: &mut Vec<PathBuf>,
    command: &'static str,
    value: &str,
    tail: &'a [String],
) -> Result<&'a [String], CliError> {
    if positionals.len() >= 2 {
        return Err(CliError::ExtraArgument { command, value: value.to_owned() });
    }
    positionals.push(PathBuf::from(value));
    Ok(tail)
}

struct VerifyReceiptDraft {
    report: Option<PathBuf>,
    expect_policy_digest: Option<String>,
    expect_source_digest: Option<String>,
    expect_toolchain_digest: Option<String>,
    emit: EmitFormat,
}

fn parse_verify_receipt(args: &[String]) -> Result<Cli, CliError> {
    let init = VerifyReceiptDraft {
        report: None,
        expect_policy_digest: None,
        expect_source_digest: None,
        expect_toolchain_digest: None,
        emit: EmitFormat::Human,
    };
    let draft = parse_verify_receipt_step(args, init)?;
    let Some(report) = draft.report else {
        return Err(CliError::MissingVerifyReceiptReport);
    };
    Ok(Cli {
        command: Command::VerifyReceipt(VerifyReceiptOptions {
            report,
            expect_policy_digest: draft.expect_policy_digest,
            expect_source_digest: draft.expect_source_digest,
            expect_toolchain_digest: draft.expect_toolchain_digest,
            emit: draft.emit,
        }),
    })
}

fn parse_verify_receipt_step(
    args: &[String],
    mut draft: VerifyReceiptDraft,
) -> Result<VerifyReceiptDraft, CliError> {
    let Some((head, tail)) = args.split_first() else {
        return Ok(draft);
    };
    let next = apply_verify_receipt_token(head, tail, &mut draft)?;
    parse_verify_receipt_step(next, draft)
}

fn apply_verify_receipt_token<'a>(
    head: &str,
    tail: &'a [String],
    draft: &mut VerifyReceiptDraft,
) -> Result<&'a [String], CliError> {
    match head {
        flag if is_help_flag(flag) => Err(help_request_error()),
        "--emit" => apply_verify_emit(tail, draft),
        "--expect-policy-digest" => {
            apply_opt_string("--expect-policy-digest", tail, &mut draft.expect_policy_digest)
        }
        "--expect-source-digest" => {
            apply_opt_string("--expect-source-digest", tail, &mut draft.expect_source_digest)
        }
        "--expect-toolchain-digest" => {
            apply_opt_string("--expect-toolchain-digest", tail, &mut draft.expect_toolchain_digest)
        }
        flag if flag.starts_with('-') => Err(CliError::UnknownFlag(flag.to_owned())),
        value => apply_single_path(&mut draft.report, "verify-receipt", value, tail),
    }
}

fn apply_verify_emit<'a>(
    tail: &'a [String],
    draft: &mut VerifyReceiptDraft,
) -> Result<&'a [String], CliError> {
    let (val, next) = take_value("--emit", tail)?;
    draft.emit = parse_emit(val)?;
    Ok(next)
}

fn apply_opt_string<'a>(
    flag: &'static str,
    tail: &'a [String],
    slot: &mut Option<String>,
) -> Result<&'a [String], CliError> {
    let (val, next) = take_value(flag, tail)?;
    *slot = Some(val.to_owned());
    Ok(next)
}

struct TrendDraft {
    reports: Vec<PathBuf>,
    emit: EmitFormat,
}

fn parse_trend(args: &[String]) -> Result<Cli, CliError> {
    let init = TrendDraft { reports: Vec::new(), emit: EmitFormat::Human };
    let draft = parse_trend_step(args, init)?;
    if draft.reports.is_empty() {
        return Err(CliError::MissingTrendReports);
    }
    Ok(Cli { command: Command::Trend(TrendOptions { reports: draft.reports, emit: draft.emit }) })
}

fn parse_trend_step(args: &[String], mut draft: TrendDraft) -> Result<TrendDraft, CliError> {
    let Some((head, tail)) = args.split_first() else {
        return Ok(draft);
    };
    let next = apply_trend_token(head, tail, &mut draft)?;
    parse_trend_step(next, draft)
}

fn apply_trend_token<'a>(
    head: &str,
    tail: &'a [String],
    draft: &mut TrendDraft,
) -> Result<&'a [String], CliError> {
    match head {
        flag if is_help_flag(flag) => Err(help_request_error()),
        "--emit" => apply_trend_emit(tail, draft),
        flag if flag.starts_with('-') => Err(CliError::UnknownFlag(flag.to_owned())),
        value => {
            draft.reports.push(PathBuf::from(value));
            Ok(tail)
        }
    }
}

fn apply_trend_emit<'a>(
    tail: &'a [String],
    draft: &mut TrendDraft,
) -> Result<&'a [String], CliError> {
    let (val, next) = take_value("--emit", tail)?;
    draft.emit = match val {
        "human" => EmitFormat::Human,
        "json" => EmitFormat::Json,
        "markdown" => EmitFormat::Markdown,
        _ => return Err(CliError::UnknownEmit(val.to_owned())),
    };
    Ok(next)
}
