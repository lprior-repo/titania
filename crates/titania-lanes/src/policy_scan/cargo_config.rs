use std::path::Path;

use toml_edit::{DocumentMut, Item, Value};

use crate::{Finding, LaneReport, RuleId, RuleIdError};

const RULE_FLAGS: &str = "BYPASS_CARGO_CONFIG_FLAGS";
const RULE_WRAPPER: &str = "BYPASS_CARGO_CONFIG_WRAPPER";
const CONFIG_NAMES: &[&str] = &["config", "config.toml"];
const RULE_PARENT: &str = "BYPASS_CARGO_CONFIG_PARENT";
const RULE_READ_ERROR: &str = "BYPASS_CARGO_CONFIG_READ_ERROR";
const RULE_PARSE_ERROR: &str = "BYPASS_CARGO_CONFIG_PARSE_ERROR";

const WRAPPER_KEYS: &[&str] =
    &["rustc-wrapper", "rustc_wrapper", "rustc-workspace-wrapper", "rustc_workspace_wrapper"];
const FLAG_KEYS: &[&str] = &["rustflags", "rustdocflags"];
const ENV_FLAG_KEYS: &[&str] = &[
    "RUSTFLAGS",
    "CARGO_ENCODED_RUSTFLAGS",
    "RUSTDOCFLAGS",
    "CARGO_BUILD_RUSTFLAGS",
    "CARGO_BUILD_RUSTDOCFLAGS",
    "RUSTUP_TOOLCHAIN",
];
const ENV_RUSTC_KEYS: &[&str] = &["RUSTC", "CARGO_BUILD_RUSTC"];
const ENV_WRAPPER_KEYS: &[&str] = &[
    "RUSTC_WRAPPER",
    "RUSTC_WORKSPACE_WRAPPER",
    "CARGO_BUILD_RUSTC_WRAPPER",
    "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER",
];

#[derive(Debug, Clone)]
struct CargoConfigRules {
    flags: RuleId,
    wrapper: RuleId,
    parent: RuleId,
    read_error: RuleId,
    parse_error: RuleId,
}

impl CargoConfigRules {
    fn new() -> Result<Self, RuleIdError> {
        Ok(Self {
            flags: RuleId::new(RULE_FLAGS)?,
            wrapper: RuleId::new(RULE_WRAPPER)?,
            parent: RuleId::new(RULE_PARENT)?,
            read_error: RuleId::new(RULE_READ_ERROR)?,
            parse_error: RuleId::new(RULE_PARSE_ERROR)?,
        })
    }
}

pub fn scan_cargo_config(report: &mut LaneReport) -> Result<(), RuleIdError> {
    std::env::current_dir().map_or(Ok(()), |cwd| scan_cargo_config_from(&cwd, report))
}

pub fn scan_cargo_config_from(start: &Path, report: &mut LaneReport) -> Result<(), RuleIdError> {
    let rules = CargoConfigRules::new()?;
    let findings = scan_target_config(start, &rules)
        .into_iter()
        .chain(parent_config_findings(start, &rules))
        .collect::<Vec<_>>();
    report.extend_finding(findings);
    Ok(())
}

fn scan_target_config(root: &Path, rules: &CargoConfigRules) -> Vec<Finding> {
    CONFIG_NAMES
        .iter()
        .flat_map(|name| scan_config_path(root, &root.join(".cargo").join(name), rules))
        .collect()
}

fn parent_config_findings(root: &Path, rules: &CargoConfigRules) -> Vec<Finding> {
    root.ancestors()
        .skip(1)
        .take_while(|dir| !dir.join(".git").exists())
        .flat_map(|dir| parent_config_findings_in_dir(root, dir, rules))
        .collect()
}

fn parent_config_findings_in_dir(
    root: &Path,
    dir: &Path,
    rules: &CargoConfigRules,
) -> Vec<Finding> {
    CONFIG_NAMES
        .iter()
        .filter_map(|name| parent_config_finding(root, &dir.join(".cargo").join(name), rules))
        .collect()
}

fn parent_config_finding(root: &Path, path: &Path, rules: &CargoConfigRules) -> Option<Finding> {
    path.is_file().then(|| {
        Finding::new(
            rules.parent.clone(),
            relative_path(root, path),
            0,
            "parent-directory Cargo config is rejected; keep lane policy config inside the target project",
        )
    })
}

fn scan_config_path(base: &Path, path: &Path, rules: &CargoConfigRules) -> Vec<Finding> {
    if !path.is_file() {
        return Vec::new();
    }
    let display = relative_path(base, path);
    match std::fs::read_to_string(path) {
        Ok(content) => document_findings(parse_config(&content), &display, rules),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => vec![read_error_finding(&error, &display, rules)],
    }
}

fn parse_config(content: &str) -> Option<DocumentMut> {
    let Ok(document) = content.parse::<DocumentMut>() else {
        return None;
    };
    Some(document)
}

fn document_findings(
    document: Option<DocumentMut>,
    path: &str,
    rules: &CargoConfigRules,
) -> Vec<Finding> {
    let Some(document) = document else {
        return vec![parse_error_finding(path, rules)];
    };
    let build_findings =
        build_item(&document).map_or_else(Vec::new, |build| build_findings(build, path, rules));
    build_findings
        .into_iter()
        .chain(target_findings(&document, path, rules))
        .chain(env_findings(&document, path, rules))
        .collect()
}

fn build_item(document: &DocumentMut) -> Option<&Item> {
    document.get("build")
}

fn target_findings(document: &DocumentMut, path: &str, rules: &CargoConfigRules) -> Vec<Finding> {
    document.get("target").and_then(Item::as_table_like).map_or_else(Vec::new, |target| {
        target.iter().flat_map(|(_, item)| collect_target_findings(item, path, rules)).collect()
    })
}

fn collect_target_findings(item: &Item, path: &str, rules: &CargoConfigRules) -> Vec<Finding> {
    rustc_override_finding(string_value(item, "rustc"), path, rules)
        .into_iter()
        .chain(
            FLAG_KEYS
                .iter()
                .flat_map(|key| flags_values(item, key))
                .map(|flag| rustflag_finding(&flag, path, rules)),
        )
        .collect()
}

fn build_findings(build: &Item, path: &str, rules: &CargoConfigRules) -> Vec<Finding> {
    let wrappers = WRAPPER_KEYS
        .iter()
        .filter_map(|key| wrapper_finding(string_value(build, key), path, rules));
    let rustc = rustc_override_finding(string_value(build, "rustc"), path, rules);
    let flags = FLAG_KEYS
        .iter()
        .flat_map(|key| flags_values(build, key))
        .map(|flag| rustflag_finding(&flag, path, rules));
    wrappers.chain(rustc).chain(flags).collect()
}

fn env_findings(document: &DocumentMut, path: &str, rules: &CargoConfigRules) -> Vec<Finding> {
    document.get("env").and_then(Item::as_table_like).map_or_else(Vec::new, |env_table| {
        env_table
            .iter()
            .filter_map(|(key, item)| env_entry_finding(key, item, path, rules))
            .collect()
    })
}

fn env_entry_finding(
    key: &str,
    item: &Item,
    path: &str,
    rules: &CargoConfigRules,
) -> Option<Finding> {
    let value = env_entry_value(item)?;
    if key == "RUSTC_BOOTSTRAP" {
        return Some(env_flag_finding(key, value, path, rules));
    }
    if ENV_FLAG_KEYS.contains(&key) && !value.is_empty() {
        return Some(env_flag_finding(key, value, path, rules));
    }
    if ENV_RUSTC_KEYS.contains(&key) && !value.is_empty() {
        return Some(env_rustc_finding(key, value, path, rules));
    }
    if ENV_WRAPPER_KEYS.contains(&key) && !value.is_empty() && value != "sccache" {
        return Some(env_rustc_finding(key, value, path, rules));
    }
    None
}

fn env_entry_value(item: &Item) -> Option<&str> {
    if let Some(value) = item.as_value().and_then(Value::as_str) {
        return Some(value);
    }
    item.as_table_like()
        .and_then(|table| table.get("value"))
        .and_then(Item::as_value)
        .and_then(Value::as_str)
}

fn string_value<'a>(table_item: &'a Item, key: &str) -> Option<&'a str> {
    table_item
        .as_table_like()
        .and_then(|table| table.get(key))
        .and_then(Item::as_value)
        .and_then(Value::as_str)
}

fn flags_values(table_item: &Item, key: &str) -> Vec<String> {
    table_item
        .as_table_like()
        .and_then(|table| table.get(key))
        .and_then(Item::as_value)
        .map(rustflags_value_to_strings)
        .into_iter()
        .flatten()
        .collect()
}

fn rustflags_value_to_strings(value: &Value) -> Vec<String> {
    if let Some(flag) = value.as_str() {
        return vec![flag.to_owned()];
    }
    if let Some(array) = value.as_array() {
        return array.iter().filter_map(Value::as_str).map(ToOwned::to_owned).collect();
    }
    vec![value.to_string()]
}

fn relative_path(base: &Path, path: &Path) -> String {
    path.strip_prefix(base).map_or_else(
        |_| path.to_string_lossy().into_owned(),
        |relative| relative.to_string_lossy().into_owned(),
    )
}

fn wrapper_finding(value: Option<&str>, path: &str, rules: &CargoConfigRules) -> Option<Finding> {
    match value {
        Some(wrapper) if !wrapper.is_empty() && wrapper != "sccache" => Some(Finding::new(
            rules.wrapper.clone(),
            path,
            0,
            format!("non-standard rustc wrapper {wrapper:?} - must be absent or sccache"),
        )),
        Some(_) | None => None,
    }
}

fn rustc_override_finding(
    value: Option<&str>,
    path: &str,
    rules: &CargoConfigRules,
) -> Option<Finding> {
    match value {
        Some(rustc) if !rustc.is_empty() => Some(Finding::new(
            rules.wrapper.clone(),
            path,
            0,
            format!("custom rustc override {rustc:?} - must not override rustc in .cargo/config"),
        )),
        Some(_) | None => None,
    }
}

fn env_flag_finding(key: &str, value: &str, path: &str, rules: &CargoConfigRules) -> Finding {
    Finding::new(
        rules.flags.clone(),
        path,
        0,
        format!(
            "forbidden [env] entry {key}={value:?} - policy flags and toolchain overrides belong outside .cargo/config"
        ),
    )
}

fn env_rustc_finding(key: &str, value: &str, path: &str, rules: &CargoConfigRules) -> Finding {
    Finding::new(
        rules.wrapper.clone(),
        path,
        0,
        format!(
            "forbidden [env] compiler override {key}={value:?} - must not replace rustc via .cargo/config"
        ),
    )
}

fn rustflag_finding(flag: &str, path: &str, rules: &CargoConfigRules) -> Finding {
    Finding::new(
        rules.flags.clone(),
        path,
        0,
        format!(
            "unexpected rustflag {flag:?} - policy flags belong in Cargo.toml, not .cargo/config"
        ),
    )
}

fn read_error_finding(error: &std::io::Error, display: &str, rules: &CargoConfigRules) -> Finding {
    Finding::new(
        rules.read_error.clone(),
        display,
        0,
        format!("cannot read Cargo config file: {error}"),
    )
}

fn parse_error_finding(path: &str, rules: &CargoConfigRules) -> Finding {
    Finding::new(
        rules.parse_error.clone(),
        path,
        0,
        format!("malformed Cargo config file at {path}: cannot parse as TOML"),
    )
}
