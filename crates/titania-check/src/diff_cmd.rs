use std::path::Path;

use titania_output::diff::{
    ReportDiff, diff_report_values, render_diff_human, render_diff_json, render_diff_markdown,
};

use crate::{
    CliDisposition, EXIT_PASS, EXIT_REJECT,
    args::EmitFormat,
    report_io::{InputRole, read_report},
};

pub(crate) fn run(
    baseline: &Path,
    current: &Path,
    emit: EmitFormat,
    fail_on_regression: bool,
) -> CliDisposition {
    let base = match read_report(InputRole::BaselineReport, baseline) {
        Ok(report) => report,
        Err(error) => return CliDisposition::input_error(error.to_string()),
    };
    let curr = match read_report(InputRole::CurrentReport, current) {
        Ok(report) => report,
        Err(error) => return CliDisposition::input_error(error.to_string()),
    };
    render_diff(&diff_report_values(&base, &curr), emit, fail_on_regression)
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
