use std::fmt;

use titania_output::{
    checkstyle::CheckstyleOutputError, codeclimate::CodeClimateError, csv_export::CsvOutputError,
    github::GithubOutputError, html_report::HtmlOutputError, junit::JunitOutputError,
    markdown::MarkdownOutputError, sarif::SarifError,
};

use crate::{aggregate::ReportJson, args::EmitFormat};

#[derive(Debug)]
pub(crate) enum ReportRenderError {
    Sarif(SarifError),
    Github(GithubOutputError),
    Junit(JunitOutputError),
    Markdown(MarkdownOutputError),
    CodeClimate(CodeClimateError),
    Checkstyle(CheckstyleOutputError),
    Csv(CsvOutputError),
    Html(HtmlOutputError),
}

impl ReportRenderError {
    const fn target(&self) -> &'static str {
        match self {
            Self::Sarif(_) => "SARIF output",
            Self::Github(_) => "GitHub annotations",
            Self::Junit(_) => "JUnit XML",
            Self::Markdown(_) => "Markdown output",
            Self::CodeClimate(_) => "CodeClimate output",
            Self::Checkstyle(_) => "Checkstyle XML",
            Self::Csv(_) => "CSV output",
            Self::Html(_) => "HTML output",
        }
    }

    fn cause(&self) -> &(dyn std::error::Error + 'static) {
        match self {
            Self::Sarif(error) => error,
            Self::Github(error) => error,
            Self::Junit(error) => error,
            Self::Markdown(error) => error,
            Self::CodeClimate(error) => error,
            Self::Checkstyle(error) => error,
            Self::Csv(error) => error,
            Self::Html(error) => error,
        }
    }
}

impl fmt::Display for ReportRenderError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "InternalError: cannot render {}: {}", self.target(), self.cause())
    }
}

impl std::error::Error for ReportRenderError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.cause())
    }
}

pub(crate) fn render_report_payload(
    report: &ReportJson,
    emit: EmitFormat,
) -> Result<String, ReportRenderError> {
    match emit {
        EmitFormat::Human => Ok(report.render_human()),
        EmitFormat::Json => Ok(report.json().to_owned()),
        EmitFormat::Sarif => report.render_sarif().map_err(ReportRenderError::Sarif),
        EmitFormat::Github => report.render_github().map_err(ReportRenderError::Github),
        EmitFormat::Junit => report.render_junit().map_err(ReportRenderError::Junit),
        EmitFormat::Markdown => report.render_markdown().map_err(ReportRenderError::Markdown),
        EmitFormat::CodeClimate => {
            report.render_codeclimate().map_err(ReportRenderError::CodeClimate)
        }
        EmitFormat::Checkstyle => report.render_checkstyle().map_err(ReportRenderError::Checkstyle),
        EmitFormat::Csv => report.render_csv().map_err(ReportRenderError::Csv),
        EmitFormat::Html => report.render_html().map_err(ReportRenderError::Html),
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use titania_output::codeclimate::render_codeclimate_from_report_json;

    use super::ReportRenderError;

    #[test]
    fn report_render_error_names_its_target_and_keeps_its_cause() {
        let cause = render_codeclimate_from_report_json("{").expect_err("truncated JSON fails");
        let error = ReportRenderError::CodeClimate(cause);
        assert!(
            error.to_string().starts_with("InternalError: cannot render CodeClimate output: "),
            "{error}"
        );
        assert!(error.source().is_some());
    }
}
