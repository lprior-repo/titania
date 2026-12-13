use std::path::{Path, PathBuf};

use serde_json::Value;
use titania_output::trends::{analyze_trend_values, render_trend_human, render_trend_markdown};

use crate::{
    CliDisposition, EXIT_PASS,
    args::{EmitFormat, TrendOptions},
    report_io::{InputRole, ReportReadError, read_report},
};

type LabeledReport = (String, Value);

pub(crate) fn run(options: &TrendOptions) -> CliDisposition {
    let loaded = match load_reports(&options.reports) {
        Ok(items) => items,
        Err(error) => return CliDisposition::input_error(error.to_string()),
    };
    let report = match analyze_trend_values(&loaded) {
        Ok(res) => res,
        Err(error) => return CliDisposition::input_error(format!("InputError: {error}")),
    };
    match options.emit() {
        EmitFormat::Human => CliDisposition::report(render_trend_human(&report), EXIT_PASS),
        EmitFormat::Markdown => CliDisposition::report(render_trend_markdown(&report), EXIT_PASS),
        EmitFormat::Json
        | EmitFormat::Sarif
        | EmitFormat::Github
        | EmitFormat::Junit
        | EmitFormat::CodeClimate
        | EmitFormat::Checkstyle
        | EmitFormat::Csv
        | EmitFormat::Html => render_json(&report),
    }
}

fn load_reports(paths: &[PathBuf]) -> Result<Vec<LabeledReport>, ReportReadError> {
    paths.iter().map(|path| read_one_report(path)).collect()
}

fn read_one_report(path: &Path) -> Result<LabeledReport, ReportReadError> {
    let raw = read_report(InputRole::Report, path)?;
    let label = path
        .file_name()
        .and_then(|s| s.to_str())
        .map_or_else(|| path.display().to_string(), str::to_owned);
    Ok((label, raw))
}

fn render_json(report: &titania_output::trends::TrendReport) -> CliDisposition {
    match serde_json::to_string_pretty(report) {
        Ok(json) => CliDisposition::report(json, EXIT_PASS),
        Err(error) => CliDisposition::internal_error(format!(
            "InternalError: cannot serialize trend report: {error}"
        )),
    }
}
