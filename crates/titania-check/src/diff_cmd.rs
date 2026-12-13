use std::{fs, path::Path};

use titania_output::diff::{
    ReportDiff, diff_report_json, render_diff_human, render_diff_json, render_diff_markdown,
};

use crate::{CliDisposition, EXIT_PASS, EXIT_REJECT, args::EmitFormat};

pub(crate) fn run(
    baseline: &Path,
    current: &Path,
    emit: EmitFormat,
    fail_on_regression: bool,
) -> CliDisposition {
    let base_text = match fs::read_to_string(baseline) {
        Ok(text) => text,
        Err(error) => {
            return CliDisposition::input_error(format!(
                "InputError: cannot read baseline report {}: {error}",
                baseline.display()
            ));
        }
    };
    let curr_text = match fs::read_to_string(current) {
        Ok(text) => text,
        Err(error) => {
            return CliDisposition::input_error(format!(
                "InputError: cannot read current report {}: {error}",
                current.display()
            ));
        }
    };
    let diff = match diff_report_json(&base_text, &curr_text) {
        Ok(diff) => diff,
        Err(error) => return CliDisposition::input_error(format!("InputError: {error}")),
    };
    render_diff(&diff, emit, fail_on_regression)
}

fn render_diff(diff: &ReportDiff, emit: EmitFormat, fail_on_regression: bool) -> CliDisposition {
    let code = if fail_on_regression && diff.regression { EXIT_REJECT } else { EXIT_PASS };
    match emit {
        EmitFormat::Human => CliDisposition::report(render_diff_human(diff), code),
        EmitFormat::Markdown => CliDisposition::report(render_diff_markdown(diff), code),
        EmitFormat::Json
        | EmitFormat::Sarif
        | EmitFormat::Github
        | EmitFormat::Junit
        | EmitFormat::CodeClimate
        | EmitFormat::Checkstyle
        | EmitFormat::Csv
        | EmitFormat::Html => match render_diff_json(diff) {
            Ok(json) => CliDisposition::report(json, code),
            Err(error) => CliDisposition::internal_error(format!(
                "InternalError: cannot serialize diff JSON: {error}"
            )),
        },
    }
}
