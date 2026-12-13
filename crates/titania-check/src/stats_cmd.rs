use std::{fs, path::Path};

use titania_output::stats::{
    ReportStats, render_stats_human, render_stats_json, stats_from_report_json,
};

use crate::{CliDisposition, EXIT_PASS, args::EmitFormat};

pub(crate) fn run(report_path: &Path, emit: EmitFormat) -> CliDisposition {
    let content = match fs::read_to_string(report_path) {
        Ok(text) => text,
        Err(error) => {
            return CliDisposition::input_error(format!(
                "InputError: cannot read report {}: {error}",
                report_path.display()
            ));
        }
    };
    let stats = match stats_from_report_json(&content) {
        Ok(stats) => stats,
        Err(error) => return CliDisposition::input_error(format!("InputError: {error}")),
    };
    render_stats(&stats, emit)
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
