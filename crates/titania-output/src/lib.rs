#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::todo,
    clippy::unimplemented
)]
#![forbid(unsafe_code)]

use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputComponent {
    Baseline,
    CatalogList,
    Checkstyle,
    CodeClimate,
    CsvExport,
    Diff,
    Doctor,
    Explain,
    Filter,
    Github,
    HtmlReport,
    Junit,
    Markdown,
    Merge,
    Sarif,
    Stats,
    Trends,
    VerifyReceipt,
}

impl OutputComponent {
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Baseline => "baseline",
            Self::CatalogList => "catalog-list",
            Self::Checkstyle => "checkstyle",
            Self::CodeClimate => "codeclimate",
            Self::CsvExport => "csv",
            Self::Diff => "diff",
            Self::Doctor => "doctor",
            Self::Explain => "explain",
            Self::Filter => "filter",
            Self::Github => "github",
            Self::HtmlReport => "html",
            Self::Junit => "junit",
            Self::Markdown => "markdown",
            Self::Merge => "merge",
            Self::Sarif => "sarif",
            Self::Stats => "stats",
            Self::Trends => "trends",
            Self::VerifyReceipt => "verify-receipt",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum OutputError {
    #[error("output is not implemented yet for {component:?}")]
    ComponentUnavailable { component: OutputComponent },
    #[error("unknown rule ID: {rule_id}")]
    UnknownRule { rule_id: String },
}

impl OutputError {
    #[must_use]
    pub const fn component_unavailable(component: OutputComponent) -> Self {
        Self::ComponentUnavailable { component }
    }

    #[must_use]
    pub fn unknown_rule(rule_id: &str) -> Self {
        Self::UnknownRule { rule_id: rule_id.to_owned() }
    }
}

pub mod baseline;
pub mod catalog_list;
pub mod checkstyle;
pub mod codeclimate;
pub mod csv_export;
pub mod diff;
pub mod doctor;
pub mod explain;
pub mod filter;
pub mod github;
pub mod html_report;
pub mod junit;
pub mod markdown;
pub mod merge;
pub mod place;
pub mod report_items;
pub mod report_shape;
pub mod sarif;
pub mod stats;
pub mod text;
pub mod trends;
pub mod verify_receipt;
