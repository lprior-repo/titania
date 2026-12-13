use std::{fs, path::Path};

use serde_json::Value;
use titania_core::ReportKind;
use titania_output::baseline::{
    BaselineCheckResult, BaselineFile, check_value_against_baseline, create_baseline_from_value,
    parse_and_verify_baseline, ratchet_baseline_from_value, render_baseline_json,
};

use crate::{
    CliDisposition, EXIT_INPUT_ERROR, EXIT_PASS, EXIT_POLICY_ERROR, EXIT_REJECT,
    args::{BaselineAction, BaselineOptions, EmitFormat},
    filter_cmd,
    report_io::{InputRole, read_report, read_text},
};

pub(crate) fn run(options: &BaselineOptions) -> CliDisposition {
    match &options.action {
        BaselineAction::Create { report, out } => run_create(report, out.as_deref()),
        BaselineAction::Check { baseline, report, emit, out, fail_on_new } => {
            run_check(baseline, report, *emit, out.as_deref(), *fail_on_new)
        }
        BaselineAction::Ratchet { baseline, report, out } => {
            run_ratchet(baseline, report, out.as_deref())
        }
    }
}

fn run_create(report_path: &Path, out: Option<&Path>) -> CliDisposition {
    let report = match read_report(InputRole::Report, report_path) {
        Ok(value) => value,
        Err(error) => return CliDisposition::input_error(error.to_string()),
    };
    emit_baseline(&create_baseline_from_value(&report), out)
}

fn run_check(
    baseline_path: &Path,
    report_path: &Path,
    emit: EmitFormat,
    out: Option<&Path>,
    fail_on_new: bool,
) -> CliDisposition {
    let (baseline, report) = match load_inputs(baseline_path, report_path) {
        Ok(inputs) => inputs,
        Err(disposition) => return disposition,
    };
    let checked = check_value_against_baseline(&baseline, &report);
    let rendered = match filter_cmd::render_value(&checked.filtered_report, emit) {
        Ok(text) => text,
        Err(error) => return CliDisposition::internal_error(error.to_string()),
    };
    emit_or_write(rendered, out, check_exit_code(&checked, fail_on_new))
}

fn check_exit_code(checked: &BaselineCheckResult, fail_on_new: bool) -> u8 {
    if !fail_on_new {
        return EXIT_PASS;
    }
    match checked.fail_on_new_outcome() {
        ReportKind::Pass => EXIT_PASS,
        ReportKind::Reject => EXIT_REJECT,
        ReportKind::PolicyError => EXIT_POLICY_ERROR,
        ReportKind::InputError => EXIT_INPUT_ERROR,
    }
}

fn run_ratchet(baseline_path: &Path, report_path: &Path, out: Option<&Path>) -> CliDisposition {
    match load_inputs(baseline_path, report_path) {
        Ok((baseline, report)) => {
            emit_baseline(&ratchet_baseline_from_value(&baseline, &report).baseline, out)
        }
        Err(disposition) => disposition,
    }
}

fn load_inputs(
    baseline_path: &Path,
    report_path: &Path,
) -> Result<(BaselineFile, Value), CliDisposition> {
    let baseline_raw = read_text(InputRole::Baseline, baseline_path)
        .map_err(|error| CliDisposition::input_error(error.to_string()))?;
    let baseline = parse_and_verify_baseline(&baseline_raw)
        .map_err(|error| CliDisposition::input_error(format!("InputError: {error}")))?;
    let report = read_report(InputRole::Report, report_path)
        .map_err(|error| CliDisposition::input_error(error.to_string()))?;
    Ok((baseline, report))
}

fn emit_baseline(baseline: &BaselineFile, out: Option<&Path>) -> CliDisposition {
    match render_baseline_json(baseline) {
        Ok(rendered) => emit_or_write(rendered, out, EXIT_PASS),
        Err(error) => CliDisposition::internal_error(format!("InternalError: {error}")),
    }
}

fn emit_or_write(rendered: String, out: Option<&Path>, exit_code: u8) -> CliDisposition {
    if let Some(path) = out {
        return write_to_path(path, &rendered, exit_code);
    }
    CliDisposition::report(rendered, exit_code)
}

fn write_to_path(path: &Path, content: &str, exit_code: u8) -> CliDisposition {
    if let Err(error) = fs::write(path, content) {
        return CliDisposition::internal_error(format!(
            "InternalError: cannot write output to {}: {error}",
            path.display()
        ));
    }
    CliDisposition::silent(exit_code)
}
