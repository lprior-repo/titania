use std::fmt;

use serde_json::Value;
use titania_output::filter::{ReportFilter, filter_report_value};

use crate::{
    CliDisposition, EXIT_PASS,
    args::{EmitFormat, FilterOptions},
    atomic_file,
    report_io::{InputRole, read_report},
};

#[derive(Debug)]
pub(crate) enum RenderValueError {
    Json(serde_json::Error),
    Sarif(serde_json::Error),
    CodeClimate(serde_json::Error),
}

impl RenderValueError {
    const fn target(&self) -> &'static str {
        match self {
            Self::Json(_) => "JSON",
            Self::Sarif(_) => "SARIF",
            Self::CodeClimate(_) => "CodeClimate JSON",
        }
    }

    const fn cause(&self) -> &serde_json::Error {
        match self {
            Self::Json(error) | Self::Sarif(error) | Self::CodeClimate(error) => error,
        }
    }
}

impl fmt::Display for RenderValueError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "InternalError: cannot serialize {}: {}", self.target(), self.cause())
    }
}

impl std::error::Error for RenderValueError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.cause())
    }
}

pub(crate) fn run(options: &FilterOptions) -> CliDisposition {
    let report = match read_report(InputRole::Report, &options.report) {
        Ok(report) => report,
        Err(error) => return CliDisposition::input_error(error.to_string()),
    };
    let filter = ReportFilter {
        rule: options.rule.clone(),
        lane: options.lane.clone(),
        file_prefix: options.file_prefix.clone(),
        effect: options.effect.clone(),
    };
    emit_value(&filter_report_value(&report, &filter), options.emit(), options.out())
}

pub(crate) fn emit_value(
    value: &Value,
    emit: EmitFormat,
    out: Option<&std::path::PathBuf>,
) -> CliDisposition {
    let rendered = match render_value(value, emit) {
        Ok(text) => text,
        Err(error) => return CliDisposition::internal_error(error.to_string()),
    };
    if let Some(path) = out {
        return write_output_file(path, &rendered, EXIT_PASS);
    }
    CliDisposition::report(rendered, EXIT_PASS)
}

pub(crate) fn write_output_file(
    path: &std::path::Path,
    content: &str,
    exit_code: u8,
) -> CliDisposition {
    if let Err(error) = atomic_file::write_output(path, content) {
        return CliDisposition::internal_error(format!(
            "InternalError: cannot write output to {}: {error}",
            path.display()
        ));
    }
    CliDisposition::silent(exit_code)
}

pub(crate) fn render_value(value: &Value, emit: EmitFormat) -> Result<String, RenderValueError> {
    match emit {
        EmitFormat::Json | EmitFormat::Human => {
            serde_json::to_string_pretty(value).map_err(RenderValueError::Json)
        }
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

fn render_sarif_value(value: &Value) -> Result<String, RenderValueError> {
    let log = titania_output::sarif::build_sarif_log(value, env!("CARGO_PKG_VERSION"));
    serde_json::to_string_pretty(&log).map_err(RenderValueError::Sarif)
}

fn render_codeclimate_value(value: &Value) -> Result<String, RenderValueError> {
    let issues = titania_output::codeclimate::build_codeclimate_issues(value);
    serde_json::to_string_pretty(&issues).map_err(RenderValueError::CodeClimate)
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use super::RenderValueError;

    fn json_error() -> serde_json::Error {
        serde_json::from_str::<serde_json::Value>("{").expect_err("truncated JSON fails")
    }

    #[test]
    fn render_value_error_names_its_target_and_keeps_its_cause() {
        let error = RenderValueError::CodeClimate(json_error());
        assert!(
            error.to_string().starts_with("InternalError: cannot serialize CodeClimate JSON: "),
            "{error}"
        );
        assert!(error.source().is_some());
        let sarif = RenderValueError::Sarif(json_error());
        assert!(sarif.to_string().starts_with("InternalError: cannot serialize SARIF: "));
    }
}
