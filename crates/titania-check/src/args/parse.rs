use std::{ffi::OsString, path::PathBuf};

use titania_core::{GateScope, Lane};

use super::{
    AggregateOptions, AggregateState, BaselineAction, BaselineOptions, CheckOptions, Cli, CliError,
    Command, DiffOptions, DoctorOptions, EmitFormat, FilterOptions, InitExceptionOptions,
    JudgeOptions, JudgeWorkerOptions, ListRulesOptions, MergeOptions, PolicyAuditOptions,
    PruneExceptionsOptions, StatsOptions, TrendOptions, USAGE, ValueTail, VerifyReceiptOptions,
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
        "judge" => parse_judge(tail),
        "judge-worker" => parse_judge_worker(tail),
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
    let options = fold_tokens(args, CheckOptions::default(), apply_check_token)?;
    Ok(Cli { command: Command::Check(options) })
}

fn apply_check_token<'a>(
    head: &str,
    tail: &'a [String],
    options: &mut CheckOptions,
) -> Result<&'a [String], CliError> {
    match head {
        flag if is_help_flag(flag) => Err(help_request_error()),
        "--scope" => take_parsed("--scope", tail, parse_scope, &mut options.scope),
        "--emit" => take_parsed("--emit", tail, parse_primary_emit, &mut options.emit),
        "--out" => take_path("--out", tail, &mut options.out),
        flag if flag.starts_with('-') => Err(CliError::UnknownFlag(flag.to_owned())),
        value => Err(CliError::UnknownSubcommand(value.to_owned())),
    }
}

fn parse_aggregate(args: &[String]) -> Result<Cli, CliError> {
    let state = fold_tokens(args, AggregateState::default(), apply_aggregate_token)?;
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

fn apply_aggregate_token<'a>(
    head: &str,
    tail: &'a [String],
    state: &mut AggregateState,
) -> Result<&'a [String], CliError> {
    match head {
        flag if is_help_flag(flag) => Err(help_request_error()),
        "--scope" => take_parsed("--scope", tail, parse_optional_scope, &mut state.scope),
        "--emit" => take_parsed("--emit", tail, parse_primary_emit, &mut state.emit),
        "--out" => take_path("--out", tail, &mut state.out),
        flag if flag.starts_with('-') => Err(CliError::UnknownFlag(flag.to_owned())),
        value => Err(CliError::ExtraArgument { command: "aggregate", value: value.to_owned() }),
    }
}

fn parse_judge(args: &[String]) -> Result<Cli, CliError> {
    let options = fold_tokens(args, JudgeOptions::default(), apply_judge_token)?;
    if options.base.is_empty() {
        return Err(CliError::MissingValue("--base"));
    }
    Ok(Cli { command: Command::Judge(options) })
}

fn apply_judge_token<'a>(
    head: &str,
    tail: &'a [String],
    options: &mut JudgeOptions,
) -> Result<&'a [String], CliError> {
    match head {
        flag if is_help_flag(flag) => Err(help_request_error()),
        "--base" => take_parsed("--base", tail, parse_text, &mut options.base),
        "--head" => take_parsed("--head", tail, parse_text, &mut options.head),
        "--approve" => {
            let (value, next) = take_value("--approve", tail)?;
            options.approvals.push(value.to_owned());
            Ok(next)
        }
        "--scope" => take_parsed("--scope", tail, parse_scope, &mut options.scope),
        "--emit" => take_parsed("--emit", tail, parse_primary_emit, &mut options.emit),
        "--out" => take_path("--out", tail, &mut options.out),
        flag if flag.starts_with('-') => Err(CliError::UnknownFlag(flag.to_owned())),
        value => Err(CliError::ExtraArgument { command: "judge", value: value.to_owned() }),
    }
}

fn parse_text(value: &str) -> Result<String, CliError> {
    if value.is_empty() {
        return Err(CliError::MissingValue("judge"));
    }
    Ok(value.to_owned())
}

fn parse_judge_worker(args: &[String]) -> Result<Cli, CliError> {
    match args {
        [scope_flag, scope, root_flag, root]
            if scope_flag == "--scope" && root_flag == "--base-root" =>
        {
            let options =
                JudgeWorkerOptions { scope: parse_scope(scope)?, base_root: PathBuf::from(root) };
            Ok(Cli { command: Command::JudgeWorker(options) })
        }
        _ => Err(CliError::UnknownSubcommand(String::from("judge-worker"))),
    }
}

fn parse_doctor(args: &[String]) -> Result<Cli, CliError> {
    let options = fold_tokens(args, DoctorOptions::default(), apply_doctor_token)?;
    Ok(Cli { command: Command::Doctor(options) })
}

fn apply_doctor_token<'a>(
    head: &str,
    tail: &'a [String],
    options: &mut DoctorOptions,
) -> Result<&'a [String], CliError> {
    match head {
        flag if is_help_flag(flag) => Err(help_request_error()),
        "--scope" => take_parsed("--scope", tail, parse_scope, &mut options.scope),
        "--emit" => take_parsed("--emit", tail, parse_emit, &mut options.emit),
        flag if flag.starts_with('-') => Err(CliError::UnknownFlag(flag.to_owned())),
        value => Err(CliError::ExtraArgument { command: "doctor", value: value.to_owned() }),
    }
}

type ValueParser<T> = fn(&str) -> Result<T, CliError>;

fn take_parsed<'a, T>(
    flag: &'static str,
    tail: &'a [String],
    parse: ValueParser<T>,
    slot: &mut T,
) -> Result<&'a [String], CliError> {
    let (value, next) = take_value(flag, tail)?;
    *slot = parse(value)?;
    Ok(next)
}

fn take_path<'a>(
    flag: &'static str,
    tail: &'a [String],
    slot: &mut Option<PathBuf>,
) -> Result<&'a [String], CliError> {
    let (value, next) = take_value(flag, tail)?;
    *slot = Some(PathBuf::from(value));
    Ok(next)
}

fn parse_optional_scope(value: &str) -> Result<Option<GateScope>, CliError> {
    parse_scope(value).map(Some)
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

fn fold_tokens<'a, D, F>(args: &'a [String], draft: D, apply: F) -> Result<D, CliError>
where
    F: Fn(&str, &'a [String], &mut D) -> Result<&'a [String], CliError>,
{
    args.iter()
        .try_fold((args, draft), |(rest, mut acc), _| match rest.split_first() {
            None => Ok((rest, acc)),
            Some((head, tail)) => apply(head, tail, &mut acc).map(|next| (next, acc)),
        })
        .map(|(_, acc)| acc)
}

fn parse_list_rules(args: &[String]) -> Result<Cli, CliError> {
    let options = fold_tokens(args, ListRulesOptions::default(), apply_list_rules_token)?;
    Ok(Cli { command: Command::ListRules(options) })
}

fn apply_list_rules_token<'a>(
    head: &str,
    tail: &'a [String],
    options: &mut ListRulesOptions,
) -> Result<&'a [String], CliError> {
    match head {
        flag if is_help_flag(flag) => Err(help_request_error()),
        "--emit" => take_parsed("--emit", tail, parse_emit, &mut options.emit),
        "--prefix" => apply_opt_string("--prefix", tail, &mut options.prefix),
        "--source" => apply_opt_string("--source", tail, &mut options.source),
        flag if flag.starts_with('-') => Err(CliError::UnknownFlag(flag.to_owned())),
        value => Err(CliError::ExtraArgument { command: "list-rules", value: value.to_owned() }),
    }
}

fn parse_policy_audit(args: &[String]) -> Result<Cli, CliError> {
    let options = fold_tokens(args, PolicyAuditOptions::default(), apply_policy_audit_token)?;
    Ok(Cli { command: Command::PolicyAudit(options) })
}

fn apply_policy_audit_token<'a>(
    head: &str,
    tail: &'a [String],
    options: &mut PolicyAuditOptions,
) -> Result<&'a [String], CliError> {
    match head {
        flag if is_help_flag(flag) => Err(help_request_error()),
        "--emit" => take_parsed("--emit", tail, parse_emit, &mut options.emit),
        "--warn-days" => take_parsed("--warn-days", tail, parse_warn_days, &mut options.warn_days),
        flag if flag.starts_with('-') => Err(CliError::UnknownFlag(flag.to_owned())),
        value => Err(CliError::ExtraArgument { command: "policy-audit", value: value.to_owned() }),
    }
}

fn parse_warn_days(value: &str) -> Result<u32, CliError> {
    value.parse::<u32>().map_err(|_parse_err| CliError::InvalidWarnDays(value.to_owned()))
}

struct DiffDraft {
    positionals: Vec<PathBuf>,
    emit: EmitFormat,
    fail_on_regression: bool,
}

fn parse_diff(args: &[String]) -> Result<Cli, CliError> {
    let draft =
        DiffDraft { positionals: Vec::new(), emit: EmitFormat::Human, fail_on_regression: false };
    let final_draft = fold_tokens(args, draft, apply_diff_token)?;
    build_diff_command(final_draft)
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
    let draft =
        fold_tokens(args, StatsDraft { report: None, emit: EmitFormat::Human }, apply_stats_token)?;
    let Some(report) = draft.report else {
        return Err(CliError::MissingStatsReport);
    };
    Ok(Cli { command: Command::Stats(StatsOptions { report, emit: draft.emit }) })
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
    let draft = fold_tokens(args, initial, apply_init_exception_flag)?;
    finalize_init_exception(draft)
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
    let draft = fold_tokens(args, initial, apply_filter_token)?;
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
    let draft = fold_tokens(args, initial, apply_merge_token)?;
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
    let options = fold_tokens(args, PruneExceptionsOptions::default(), apply_prune_token)?;
    Ok(Cli { command: Command::PruneExceptions(options) })
}

fn apply_prune_token<'a>(
    head: &str,
    tail: &'a [String],
    options: &mut PruneExceptionsOptions,
) -> Result<&'a [String], CliError> {
    match head {
        flag if is_help_flag(flag) => Err(help_request_error()),
        "--write" => {
            options.write = true;
            Ok(tail)
        }
        "--emit" => apply_prune_emit(tail, options),
        flag if flag.starts_with('-') => Err(CliError::UnknownFlag(flag.to_owned())),
        value => {
            Err(CliError::ExtraArgument { command: "prune-exceptions", value: value.to_owned() })
        }
    }
}

fn apply_prune_emit<'a>(
    tail: &'a [String],
    options: &mut PruneExceptionsOptions,
) -> Result<&'a [String], CliError> {
    let (val, next) = take_value("--emit", tail)?;
    options.emit = parse_emit(val)?;
    Ok(next)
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
    let draft = fold_tokens(
        args,
        BaselineCreateDraft { report: None, out: None },
        apply_baseline_create_token,
    )?;
    let Some(report) = draft.report else {
        return Err(CliError::MissingBaselineArgs("create requires <report.json>"));
    };
    Ok(Cli {
        command: Command::Baseline(BaselineOptions {
            action: BaselineAction::Create { report, out: draft.out },
        }),
    })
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
    let draft = fold_tokens(args, init, apply_baseline_check_token)?;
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
    let draft = fold_tokens(args, init, apply_baseline_ratchet_token)?;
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
    let draft = fold_tokens(args, init, apply_verify_receipt_token)?;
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
    let draft = fold_tokens(args, init, apply_trend_token)?;
    if draft.reports.is_empty() {
        return Err(CliError::MissingTrendReports);
    }
    Ok(Cli { command: Command::Trend(TrendOptions { reports: draft.reports, emit: draft.emit }) })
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

// v1.5 Kani lane: panic-freedom and exactness proofs for CLI parsing and
// dispatch. Each harness keeps its inputs small so CBMC stays bounded.
#[cfg(kani)]
mod kani_proofs {
    use titania_core::{GateScope, Lane};

    use super::{
        CliError, EmitFormat, parse_emit, parse_lane, parse_scope, parse_subcommand,
        parse_warn_days,
    };

    const ALL_LANES: [Lane; 12] = [
        Lane::Fmt,
        Lane::Compile,
        Lane::Clippy,
        Lane::AstGrep,
        Lane::Dylint,
        Lane::PanicScan,
        Lane::PolicyScan,
        Lane::Test,
        Lane::Deny,
        Lane::Build,
        Lane::Kani,
        Lane::Mutants,
    ];

    fn any_lane() -> Lane {
        let index: usize = kani::any();
        kani::assume(index < ALL_LANES.len());
        ALL_LANES[index]
    }

    /// Up to `N` symbolic ASCII bytes on the stack, with their length.
    fn bounded_ascii<const N: usize>() -> ([u8; N], usize) {
        let len: usize = kani::any();
        kani::assume(len <= N);
        let bytes: [u8; N] = kani::any();
        kani::assume(bytes.iter().all(u8::is_ascii));
        (bytes, len)
    }

    fn as_str(bytes: &[u8]) -> &str {
        match core::str::from_utf8(bytes) {
            Ok(text) => text,
            Err(_) => {
                kani::assert(false, "ASCII bytes are valid UTF-8");
                ""
            }
        }
    }

    #[kani::proof]
    #[kani::unwind(16)]
    fn parse_lane_accepts_every_file_stem() {
        let lane = any_lane();
        let parsed = parse_lane(lane.file_stem());
        kani::assert(matches!(parsed, Ok(got) if got == lane), "file stem parses to its lane");
    }

    #[kani::proof]
    #[kani::unwind(8)]
    fn parse_lane_rejects_short_unknown_input_exactly() {
        let (bytes, len) = bounded_ascii::<3>();
        let value = as_str(&bytes[..len]);
        match parse_lane(value) {
            Ok(lane) => kani::assert(lane.file_stem() == value, "only a file stem is accepted"),
            Err(CliError::UnknownLane(echoed)) => {
                kani::assert(echoed == value, "unknown lane echoes the input");
            }
            Err(_) => kani::assert(false, "parse_lane fails only with UnknownLane"),
        }
    }

    #[kani::proof]
    #[kani::unwind(10)]
    fn parse_scope_is_exact() {
        let (bytes, len) = bounded_ascii::<7>();
        let value = as_str(&bytes[..len]);
        match parse_scope(value) {
            Ok(GateScope::Edit) => kani::assert(value == "edit", "edit"),
            Ok(GateScope::Prepush) => kani::assert(value == "prepush", "prepush"),
            Ok(GateScope::Release) => kani::assert(value == "release", "release"),
            Ok(_) => kani::assert(false, "no other scope parses in v1"),
            Err(CliError::UnknownScope(echoed)) => kani::assert(echoed == value, "echoes input"),
            Err(_) => kani::assert(false, "parse_scope fails only with UnknownScope"),
        }
    }

    #[kani::proof]
    #[kani::unwind(8)]
    fn parse_emit_is_exact() {
        let (bytes, len) = bounded_ascii::<5>();
        let value = as_str(&bytes[..len]);
        match parse_emit(value) {
            Ok(EmitFormat::Human) => kani::assert(value == "human", "human"),
            Ok(EmitFormat::Json) => kani::assert(value == "json", "json"),
            Ok(_) => kani::assert(false, "parse_emit yields only human or json"),
            Err(CliError::UnknownEmit(echoed)) => kani::assert(echoed == value, "echoes input"),
            Err(_) => kani::assert(false, "parse_emit fails only with UnknownEmit"),
        }
    }

    /// Arithmetic: up to four decimal digits parse to exactly their value.
    #[kani::proof]
    #[kani::unwind(6)]
    fn parse_warn_days_matches_decimal_value() {
        let len: usize = kani::any();
        kani::assume((1..=4).contains(&len));
        let digits: [u8; 4] = kani::any();
        kani::assume(digits.iter().all(|digit| *digit <= 9));
        let ascii = digits.map(|digit| b'0' + digit);
        let expected = digits[..len].iter().fold(0_u32, |acc, d| acc * 10 + u32::from(*d));
        kani::assert(
            matches!(parse_warn_days(as_str(&ascii[..len])), Ok(days) if days == expected),
            "digits parse to their decimal value",
        );
    }

    /// Arithmetic: values just above u32::MAX are rejected, never wrapped.
    #[kani::proof]
    #[kani::unwind(14)]
    fn parse_warn_days_rejects_overflow() {
        let last: u8 = kani::any();
        kani::assume(last >= 6 && last <= 9);
        // 4294967295 is u32::MAX, so 429496729 followed by 6..=9 overflows.
        let mut text = String::from("429496729");
        text.push(char::from(b'0' + last));
        kani::assert(
            matches!(parse_warn_days(&text), Err(CliError::InvalidWarnDays(ref v)) if *v == text),
            "values above u32::MAX are rejected",
        );
    }

    /// Dispatch: a short unknown head word never panics and is echoed back.
    #[kani::proof]
    #[kani::unwind(8)]
    fn parse_subcommand_unknown_head_is_rejected() {
        let (bytes, len) = bounded_ascii::<3>();
        let head = as_str(&bytes[..len]);
        kani::assume(!head.starts_with('-'));
        let result = parse_subcommand(head, &[], &[]);
        kani::assert(
            matches!(result, Err(CliError::UnknownSubcommand(ref echoed)) if *echoed == head),
            "unknown subcommand is rejected with the input echoed",
        );
    }
}
