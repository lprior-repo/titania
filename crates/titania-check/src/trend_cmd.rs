use std::{
    fs,
    path::{Path, PathBuf},
};

use titania_output::trends::{analyze_trend_jsons, render_trend_human, render_trend_markdown};

use crate::{
    CliDisposition, EXIT_PASS,
    args::{EmitFormat, TrendOptions},
};

type LabeledReport = (String, String);

pub(crate) fn run(options: &TrendOptions) -> CliDisposition {
    let loaded = match load_reports(&options.reports) {
        Ok(items) => items,
        Err(error) => return CliDisposition::input_error(error),
    };
    let report = match analyze_trend_jsons(&loaded) {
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

fn load_reports(paths: &[PathBuf]) -> Result<Vec<LabeledReport>, String> {
    let mut loaded: Vec<LabeledReport> = Vec::with_capacity(paths.len());
    for path in paths {
        loaded.push(read_one_report(path)?);
    }
    Ok(loaded)
}

fn read_one_report(path: &Path) -> Result<LabeledReport, String> {
    let raw = fs::read_to_string(path)
        .map_err(|error| format!("InputError: cannot read report {}: {error}", path.display()))?;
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
