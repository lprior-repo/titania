use std::collections::BTreeMap;

use titania_core::Digest;
use toml_edit::{DocumentMut, Item, TableLike, Value};

use crate::PolicyDefaults;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PolicyDigest {
    digest: Digest,
}

impl PolicyDigest {
    #[must_use]
    pub fn compute(
        defaults: &PolicyDefaults,
        policy_toml: Option<&str>,
        exceptions_toml: Option<&str>,
        deny_toml: Option<&str>,
        clippy_toml: Option<&str>,
    ) -> Self {
        let mut payload = String::new();
        push_segment(&mut payload, "binary_defaults", &canonical_defaults(defaults));
        push_segment(&mut payload, "policy_toml", &canonical_toml(policy_toml));
        push_segment(&mut payload, "exceptions_toml", &canonical_toml(exceptions_toml));
        push_segment(&mut payload, "deny_toml", &canonical_toml(deny_toml));
        push_segment(&mut payload, "clippy_toml", &canonical_toml(clippy_toml));
        Self { digest: Digest::from_bytes(payload.as_bytes()) }
    }

    #[must_use]
    pub fn as_hex(&self) -> &str {
        self.digest.as_hex()
    }

    #[must_use]
    pub const fn digest(&self) -> &Digest {
        &self.digest
    }
}

fn canonical_defaults(defaults: &PolicyDefaults) -> String {
    let mut out = String::new();
    push_segment(&mut out, "schema_version", &defaults.schema_version.to_string());
    push_segment(&mut out, "profile_name", &defaults.profile_name);
    out.push_str(&canonical_string_list("sources", &defaults.sources));
    out.push_str(&canonical_string_list(
        "architecture.core_dirs",
        &defaults.architecture.core_dirs,
    ));
    out.push_str(&canonical_string_list(
        "architecture.infra_crates",
        &defaults.architecture.infra_crates,
    ));
    push_segment(&mut out, "embedded", bool_text(defaults.embedded));
    out
}

fn canonical_toml(input: Option<&str>) -> String {
    let Some(text) = input else {
        return String::new();
    };
    match text.parse::<DocumentMut>() {
        Ok(document) => canonical_table_like(document.as_table()),
        Err(_error) => canonical_invalid_toml(text),
    }
}

fn canonical_invalid_toml(text: &str) -> String {
    let mut out = String::new();
    push_segment(&mut out, "invalid_toml_raw", text);
    out
}

fn canonical_table_like(table: &dyn TableLike) -> String {
    let sorted: BTreeMap<&str, &Item> = table.iter().collect();
    let entries = sorted
        .iter()
        .map(|(key, item)| {
            let mut entry = String::new();
            push_segment(&mut entry, "key", key);
            entry.push_str(&canonical_item(item));
            entry
        })
        .collect::<String>();
    let mut out = String::new();
    out.push_str("table");
    push_len(&mut out, sorted.len());
    out.push_str(&entries);
    out
}

fn canonical_item(item: &Item) -> String {
    match item {
        Item::None => segment("none", ""),
        Item::Value(value) => canonical_value(value),
        Item::Table(table) => canonical_table_like(table),
        Item::ArrayOfTables(tables) => {
            let entries = tables.iter().map(|t| canonical_table_like(t)).collect::<String>();
            let mut out = String::new();
            out.push_str("array");
            push_len(&mut out, tables.len());
            out.push_str(&entries);
            out
        }
    }
}

fn canonical_value(value: &Value) -> String {
    match value {
        Value::String(v) => segment("string", v.value()),
        Value::Integer(v) => segment("integer", &v.value().to_string()),
        Value::Float(v) => segment("float", &v.value().to_string()),
        Value::Boolean(v) => segment("boolean", bool_text(*v.value())),
        Value::Datetime(v) => segment("datetime", &v.value().to_string()),
        Value::Array(arr) => canonical_array(arr),
        Value::InlineTable(table) => canonical_table_like(table),
    }
}

fn canonical_array(values: &toml_edit::Array) -> String {
    let entries = values.iter().map(canonical_value).collect::<String>();
    let mut out = String::new();
    out.push_str("array");
    push_len(&mut out, values.len());
    out.push_str(&entries);
    out
}

fn canonical_string_list(label: &str, values: &[String]) -> String {
    let entries = values.iter().map(|value| segment("item", value)).collect::<String>();
    let mut out = String::new();
    out.push_str(label);
    push_len(&mut out, values.len());
    out.push_str(&entries);
    out
}

fn segment(label: &str, text: &str) -> String {
    let mut out = String::new();
    push_segment(&mut out, label, text);
    out
}

fn push_segment(out: &mut String, label: &str, text: &str) {
    out.push_str(label);
    push_len(out, text.len());
    out.push_str(text);
}

fn push_len(out: &mut String, len: usize) {
    out.push(':');
    out.push_str(&len.to_string());
    out.push(':');
}

const fn bool_text(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}
