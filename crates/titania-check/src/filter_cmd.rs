use std::fs;

use serde_json::Value;
use titania_output::filter::{ReportFilter, filter_report_json};

use crate::{
    CliDisposition, EXIT_PASS,
    args::{EmitFormat, FilterOptions},
};

pub(crate) fn run(options: &FilterOptions) -> CliDisposition {
    let raw = match fs::read_to_string(&options.report) {
        Ok(text) => text,
        Err(error) => {
            return CliDisposition::input_error(format!(
                "InputError: cannot read report {}: {error}",
                options.report.display()
            ));
        }
    };
    let filter = ReportFilter {
        rule: options.rule.clone(),
        lane: options.lane.clone(),
        file_prefix: options.file_prefix.clone(),
        effect: options.effect.clone(),
    };
    let filtered = match filter_report_json(&raw, &filter) {
        Ok(value) => value,
        Err(error) => return CliDisposition::input_error(format!("InputError: {error}")),
    };
    emit_value(&filtered, options.emit(), options.out())
}

pub(crate) fn emit_value(
    value: &Value,
    emit: EmitFormat,
    out: Option<&std::path::PathBuf>,
) -> CliDisposition {
    let rendered = match render_value(value, emit) {
        Ok(text) => text,
        Err(error) => return CliDisposition::internal_error(error),
    };
    if let Some(path) = out {
        return write_output_file(path, &rendered);
    }
    CliDisposition::report(rendered, EXIT_PASS)
}

fn write_output_file(path: &std::path::Path, content: &str) -> CliDisposition {
    if let Err(error) = fs::write(path, content) {
        return CliDisposition::internal_error(format!(
            "InternalError: cannot write output to {}: {error}",
            path.display()
        ));
    }
    CliDisposition::silent(EXIT_PASS)
}

pub(crate) fn render_value(value: &Value, emit: EmitFormat) -> Result<String, String> {
    match emit {
        EmitFormat::Json | EmitFormat::Human => serde_json::to_string_pretty(value)
            .map_err(|error| format!("InternalError: cannot serialize JSON: {error}")),
        EmitFormat::Sarif => render_sarif_value(value),
        EmitFormat::Github => Ok(titania_output::github::render_github_value(value)),
        EmitFormat::Junit => Ok(titania_output::junit::render_junit_value(value)),
        EmitFormat::Markdown => Ok(titania_output::markdown::render_markdown_value(value)),
        EmitFormat::CodeClimate => render_codeclimate_value(value),
        EmitFormat::Checkstyle => Ok(titania_output::checkstyle::render_checkstyle_value(value)),
        EmitFormat::Csv => Ok(titania_output::csv_export::render_csv_value(value)),
        EmitFormat::Html => Ok(titania_output::html_report::render_html_value(value)),
    }
}

fn render_sarif_value(value: &Value) -> Result<String, String> {
    let log = titania_output::sarif::build_sarif_log(value, env!("CARGO_PKG_VERSION"));
    serde_json::to_string_pretty(&log)
        .map_err(|error| format!("InternalError: cannot serialize SARIF: {error}"))
}

fn render_codeclimate_value(value: &Value) -> Result<String, String> {
    let issues = titania_output::codeclimate::build_codeclimate_issues(value);
    serde_json::to_string_pretty(&issues)
        .map_err(|error| format!("InternalError: cannot serialize CodeClimate JSON: {error}"))
}
