use std::{fs, path::Path};

use titania_output::baseline::{
    check_report_json_against_baseline, create_baseline_from_report_json,
    ratchet_baseline_from_json, render_baseline_json,
};

use crate::{
    CliDisposition, EXIT_PASS, EXIT_REJECT,
    args::{BaselineAction, BaselineOptions, EmitFormat},
    filter_cmd,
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
    let raw = match fs::read_to_string(report_path) {
        Ok(text) => text,
        Err(error) => return read_error("report", report_path, &error),
    };
    let baseline = match create_baseline_from_report_json(&raw) {
        Ok(file) => file,
        Err(error) => return CliDisposition::input_error(format!("InputError: {error}")),
    };
    let rendered = match render_baseline_json(&baseline) {
        Ok(text) => text,
        Err(error) => return CliDisposition::internal_error(format!("InternalError: {error}")),
    };
    emit_or_write(rendered, out, EXIT_PASS)
}

fn run_check(
    baseline_path: &Path,
    report_path: &Path,
    emit: EmitFormat,
    out: Option<&Path>,
    fail_on_new: bool,
) -> CliDisposition {
    let baseline_raw = match fs::read_to_string(baseline_path) {
        Ok(text) => text,
        Err(error) => return read_error("baseline", baseline_path, &error),
    };
    let report_raw = match fs::read_to_string(report_path) {
        Ok(text) => text,
        Err(error) => return read_error("report", report_path, &error),
    };
    let checked = match check_report_json_against_baseline(&baseline_raw, &report_raw) {
        Ok(res) => res,
        Err(error) => return CliDisposition::input_error(format!("InputError: {error}")),
    };
    let rendered = match filter_cmd::render_value(&checked.filtered_report, emit) {
        Ok(text) => text,
        Err(error) => return CliDisposition::internal_error(error.to_string()),
    };
    let exit_code =
        if fail_on_new && checked.summary.new_count > 0 { EXIT_REJECT } else { EXIT_PASS };
    emit_or_write(rendered, out, exit_code)
}

fn run_ratchet(baseline_path: &Path, report_path: &Path, out: Option<&Path>) -> CliDisposition {
    let baseline_raw = match fs::read_to_string(baseline_path) {
        Ok(text) => text,
        Err(error) => return read_error("baseline", baseline_path, &error),
    };
    let report_raw = match fs::read_to_string(report_path) {
        Ok(text) => text,
        Err(error) => return read_error("report", report_path, &error),
    };
    let ratcheted = match ratchet_baseline_from_json(&baseline_raw, &report_raw) {
        Ok(res) => res,
        Err(error) => return CliDisposition::input_error(format!("InputError: {error}")),
    };
    let rendered = match render_baseline_json(&ratcheted.baseline) {
        Ok(text) => text,
        Err(error) => return CliDisposition::internal_error(format!("InternalError: {error}")),
    };
    emit_or_write(rendered, out, EXIT_PASS)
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

fn read_error(kind: &str, path: &Path, error: &std::io::Error) -> CliDisposition {
    CliDisposition::input_error(format!(
        "InputError: cannot read {kind} {}: {error}",
        path.display()
    ))
}
