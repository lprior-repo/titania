use std::path::Path;

use titania_output::stats::{
    ReportStats, compute_report_stats, render_stats_human, render_stats_json,
};

use crate::{
    CliDisposition, EXIT_PASS,
    args::EmitFormat,
    report_io::{InputRole, read_report},
};

pub(crate) fn run(report_path: &Path, emit: EmitFormat) -> CliDisposition {
    match read_report(InputRole::Report, report_path) {
        Ok(report) => render_stats(&compute_report_stats(&report), emit),
        Err(error) => CliDisposition::input_error(error.to_string()),
    }
}

fn render_stats(stats: &ReportStats, emit: EmitFormat) -> CliDisposition {
    match emit {
        EmitFormat::Human => CliDisposition::report(render_stats_human(stats), EXIT_PASS),
        EmitFormat::Json
        | EmitFormat::Sarif
        | EmitFormat::Github
        | EmitFormat::Junit
        | EmitFormat::Markdown
        | EmitFormat::CodeClimate
        | EmitFormat::Checkstyle
        | EmitFormat::Csv
        | EmitFormat::Html => match render_stats_json(stats) {
            Ok(json) => CliDisposition::report(json, EXIT_PASS),
            Err(error) => CliDisposition::internal_error(format!(
                "InternalError: cannot serialize stats JSON: {error}"
            )),
        },
    }
}
