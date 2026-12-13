use serde::Serialize;
use titania_core::{CatalogRow, catalog_rows};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuleListFilter {
    pub prefix: Option<String>,
    pub source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RuleCatalogItem {
    pub rule_id: String,
    pub source: String,
    pub effect: String,
    pub repair_class: String,
    pub pattern: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RuleCatalogListing {
    pub count: usize,
    pub rules: Vec<RuleCatalogItem>,
}

#[must_use]
pub fn filter_catalog_rows(filter: &RuleListFilter) -> Vec<&'static CatalogRow> {
    catalog_rows().iter().filter(|row| matches_filter(row, filter)).collect()
}

fn matches_filter(row: &CatalogRow, filter: &RuleListFilter) -> bool {
    let prefix_ok = filter.prefix.as_deref().is_none_or(|prefix| {
        row.rule_id.to_ascii_uppercase().starts_with(&prefix.to_ascii_uppercase())
    });
    let source_ok =
        filter.source.as_deref().is_none_or(|source| source_matches(row.source, source));
    prefix_ok && source_ok
}

fn source_matches(row_source: &str, wanted: &str) -> bool {
    row_source.eq_ignore_ascii_case(wanted)
        || row_source.split('+').any(|part| part.eq_ignore_ascii_case(wanted))
}

#[must_use]
pub fn build_catalog_listing(filter: &RuleListFilter) -> RuleCatalogListing {
    let rules: Vec<RuleCatalogItem> = filter_catalog_rows(filter)
        .into_iter()
        .map(|row| RuleCatalogItem {
            rule_id: row.rule_id.to_owned(),
            source: row.source.to_owned(),
            effect: row.effect.to_owned(),
            repair_class: row.repair_class.to_owned(),
            pattern: row.pattern.to_owned(),
            description: row.description.to_owned(),
        })
        .collect();
    RuleCatalogListing { count: rules.len(), rules }
}

pub fn render_catalog_json(filter: &RuleListFilter) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(&build_catalog_listing(filter))
}

#[must_use]
pub fn render_catalog_human(filter: &RuleListFilter) -> String {
    let rows = filter_catalog_rows(filter);
    let mut lines = Vec::with_capacity(rows.len().saturating_add(1));
    lines.push(String::from("RULE_ID\tSOURCE\tEFFECT\tREPAIR\tDESCRIPTION\n"));
    for row in rows {
        lines.push(format!(
            "{}\t{}\t{}\t{}\t{}\n",
            row.rule_id, row.source, row.effect, row.repair_class, row.description
        ));
    }
    lines.concat()
}
