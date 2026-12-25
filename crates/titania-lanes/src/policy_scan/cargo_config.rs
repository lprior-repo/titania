use std::path::{Path, PathBuf};

use toml_edit::{DocumentMut, Item, TableLike, Value};

use crate::{Finding, LaneReport, RuleId, RuleIdError};

const RULE_FLAGS: &str = "BYPASS_CARGO_CONFIG_FLAGS";
const RULE_WRAPPER: &str = "BYPASS_CARGO_CONFIG_WRAPPER";
const RULE_REDIRECT: &str = "BYPASS_CARGO_CONFIG_REDIRECT";
const CONFIG_NAMES: &[&str] = &["config", "config.toml"];
const RULE_PARENT: &str = "BYPASS_CARGO_CONFIG_PARENT";
pub(super) const RULE_READ_ERROR: &str = "BYPASS_CARGO_CONFIG_READ_ERROR";
pub(super) const RULE_PARSE_ERROR: &str = "BYPASS_CARGO_CONFIG_PARSE_ERROR";

const WRAPPER_KEYS: &[&str] =
    &["rustc-wrapper", "rustc_wrapper", "rustc-workspace-wrapper", "rustc_workspace_wrapper"];
const FLAG_KEYS: &[&str] = &["rustflags", "rustdocflags"];
const BUILD_REDIRECT_KEYS: &[&str] = &["build-dir", "target-dir", "target_dir", "target"];
const TARGET_REDIRECT_KEYS: &[&str] = &["runner", "linker"];
const ALLOWED_LINKER: &str = "dylint-link";
const REDIRECT_TABLES: &[&str] = &["patch", "paths", "registries", "source"];
const FLAG_TABLES: &[&str] = &["profile", "unstable"];
const SHADOWED_COMMANDS: &[&str] = &[
    "audit", "bench", "build", "check", "clippy", "deny", "doc", "dylint", "fetch", "fmt",
    "geiger", "kani", "metadata", "mutants", "nextest", "test", "vet",
];
const SKIPPED_ROOT_DIRS: &[&str] = &[".beads", ".moon", ".titania", ".worktrees", "target"];
const ENV_FLAG_KEYS: &[&str] = &[
    "RUSTFLAGS",
    "CARGO_ENCODED_RUSTFLAGS",
    "RUSTDOCFLAGS",
    "CARGO_ENCODED_RUSTDOCFLAGS",
    "CARGO_BUILD_RUSTFLAGS",
    "CARGO_BUILD_RUSTDOCFLAGS",
];
const ENV_RUSTC_KEYS: &[&str] = &["RUSTC", "RUSTDOC", "CARGO_BUILD_RUSTC", "CARGO_BUILD_RUSTDOC"];
const ENV_WRAPPER_KEYS: &[&str] = &[
    "RUSTC_WRAPPER",
    "RUSTC_WORKSPACE_WRAPPER",
    "CARGO_BUILD_RUSTC_WRAPPER",
    "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER",
];
const POLICY_ENV_PREFIXES: &[&str] =
    &["CARGO_", "CLIPPY_", "DYLD_", "DYLINT_", "LD_", "RUSTUP_", "TITANIA_"];
const RUST_TEST_ENV_PREFIX: &str = "RUST_TEST_";
const ALLOWED_RUST_TEST_ENV: &str = "RUST_TEST_THREADS";

#[derive(Debug, Clone)]
struct CargoConfigRules {
    flags: RuleId,
    wrapper: RuleId,
    redirect: RuleId,
    parent: RuleId,
    read_error: RuleId,
    parse_error: RuleId,
}

impl CargoConfigRules {
    fn new() -> Result<Self, RuleIdError> {
        Ok(Self {
            flags: RuleId::new(RULE_FLAGS)?,
            wrapper: RuleId::new(RULE_WRAPPER)?,
            redirect: RuleId::new(RULE_REDIRECT)?,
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
        .chain(nested_config_findings(start, &rules))
        .collect::<Vec<_>>();
    report.extend_finding(findings);
    Ok(())
}

fn scan_target_config(root: &Path, rules: &CargoConfigRules) -> Vec<Finding> {
    config_findings_in_dir(root, root, rules)
}

fn config_findings_in_dir(root: &Path, dir: &Path, rules: &CargoConfigRules) -> Vec<Finding> {
    CONFIG_NAMES
        .iter()
        .flat_map(|name| scan_config_path(root, &dir.join(".cargo").join(name), rules))
        .collect()
}

fn parent_config_findings(root: &Path, rules: &CargoConfigRules) -> Vec<Finding> {
    root.ancestors()
        .skip(1)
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

fn nested_config_findings(root: &Path, rules: &CargoConfigRules) -> Vec<Finding> {
    let mut pending = vec![root.to_path_buf()];
    let mut findings = Vec::new();
    while let Some(dir) = pending.pop() {
        let listing = child_dirs(root, &dir);
        let unreadable = listing.as_ref().err();
        let display = relative_path(root, &dir);
        findings.extend(unreadable.map(|error| read_error_finding(error, &display, rules)));
        let children = listing.into_iter().flatten().collect::<Vec<_>>();
        findings
            .extend(children.iter().flat_map(|child| config_findings_in_dir(root, child, rules)));
        pending.extend(children.into_iter().filter(|child| !child.is_symlink()));
    }
    findings
}

fn child_dirs(root: &Path, dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let entries = std::fs::read_dir(dir)?.collect::<std::io::Result<Vec<_>>>()?;
    let paths = entries.into_iter().map(|entry| entry.path());
    Ok(paths.filter(|path| path.is_dir() && !is_skipped_dir(root, dir, path)).collect())
}

fn is_skipped_dir(root: &Path, parent: &Path, path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name == ".git" || (parent == root && SKIPPED_ROOT_DIRS.contains(&name)))
}

fn scan_config_path(base: &Path, path: &Path, rules: &CargoConfigRules) -> Vec<Finding> {
    let display = relative_path(base, path);
    if !path.is_file() {
        let error = std::io::Error::other("it is not a regular file");
        let odd = path.exists().then(|| read_error_finding(&error, &display, rules));
        return odd.into_iter().collect();
    }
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
        .chain(redirect_table_findings(&document, path, rules))
        .chain(flag_table_findings(&document, path, rules))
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
        .chain(target_redirect_findings(item, path, rules))
        .chain(native_library_findings(item, path, rules))
        .collect()
}

fn native_library_findings(item: &Item, path: &str, rules: &CargoConfigRules) -> Vec<Finding> {
    let entries = item.as_table_like().into_iter().flat_map(TableLike::iter);
    entries
        .filter(|(_, value)| value.is_table_like())
        .map(|(links, _)| {
            redirect_finding(
                path,
                rules,
                format!("[target] {links} table replaces a dependency's build script; remove it"),
            )
        })
        .collect()
}

fn target_redirect_findings(item: &Item, path: &str, rules: &CargoConfigRules) -> Vec<Finding> {
    TARGET_REDIRECT_KEYS
        .iter()
        .filter_map(|key| target_redirect_finding(item, key, path, rules))
        .collect()
}

fn target_redirect_finding(
    item: &Item,
    key: &str,
    path: &str,
    rules: &CargoConfigRules,
) -> Option<Finding> {
    raw_value(item, key)
        .filter(|value| !is_allowed_target_value(key, value))
        .map(|value| {
            redirect_finding(
                path,
                rules,
                format!(
                    "[target] {key} = {value:?} replaces the program cargo runs or links; keep it at the default"
                ),
            )
        })
}

fn is_allowed_target_value(key: &str, value: &str) -> bool {
    key == "linker" && value == ALLOWED_LINKER
}

fn build_findings(build: &Item, path: &str, rules: &CargoConfigRules) -> Vec<Finding> {
    let wrappers = WRAPPER_KEYS
        .iter()
        .filter_map(|key| wrapper_finding(string_value(build, key), path, rules));
    let rustc = rustc_override_finding(string_value(build, "rustc"), path, rules);
    let rustdoc = rustdoc_override_finding(string_value(build, "rustdoc"), path, rules);
    let redirects = BUILD_REDIRECT_KEYS
        .iter()
        .filter_map(|key| build_redirect_finding(build, key, path, rules));
    let flags = FLAG_KEYS
        .iter()
        .flat_map(|key| flags_values(build, key))
        .map(|flag| rustflag_finding(&flag, path, rules));
    wrappers.chain(rustc).chain(rustdoc).chain(redirects).chain(flags).collect()
}

fn build_redirect_finding(
    build: &Item,
    key: &str,
    path: &str,
    rules: &CargoConfigRules,
) -> Option<Finding> {
    raw_value(build, key).map(|value| {
        redirect_finding(
            path,
            rules,
            format!(
                "[build] {key} = {value:?} redirects build output; the lane must build into its own target directory"
            ),
        )
    })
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
    if value.is_empty() && !env_option(item, "force") {
        return None;
    }
    let safe_wrapper = value == "sccache" && !env_option(item, "relative");
    if key == "PATH"
        || ENV_RUSTC_KEYS.contains(&key)
        || (ENV_WRAPPER_KEYS.contains(&key) && !safe_wrapper)
    {
        return Some(env_rustc_finding(key, value, path, rules));
    }
    let is_flag = ENV_FLAG_KEYS.contains(&key) || is_policy_env_key(key);
    is_flag.then(|| env_flag_finding(key, value, path, rules))
}

fn env_option(item: &Item, name: &str) -> bool {
    let option = item.as_table_like().and_then(|table| table.get(name));
    option.and_then(Item::as_bool) == Some(true)
}

fn is_policy_env_key(key: &str) -> bool {
    POLICY_ENV_PREFIXES.iter().any(|prefix| key.starts_with(prefix))
        || (key.starts_with(RUST_TEST_ENV_PREFIX) && key != ALLOWED_RUST_TEST_ENV)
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

fn redirect_table_findings(
    document: &DocumentMut,
    path: &str,
    rules: &CargoConfigRules,
) -> Vec<Finding> {
    let tables = REDIRECT_TABLES.iter().copied().filter(|key| document.get(key).is_some()).map(
        |key| {
            redirect_finding(
                path,
                rules,
                format!(
                    "[{key}] table in .cargo config redirects dependency sources; keep dependency resolution in Cargo.toml"
                ),
            )
        },
    );
    let include = document.get("include").map(|_| {
        redirect_finding(
            path,
            rules,
            "include in .cargo config pulls in another config file outside lane review".to_owned(),
        )
    });
    tables
        .chain(include)
        .chain(registry_redirect(document, path, rules))
        .chain(alias_findings(document, path, rules))
        .collect()
}

fn registry_redirect(
    document: &DocumentMut,
    path: &str,
    rules: &CargoConfigRules,
) -> Option<Finding> {
    let registry = document.get("registry").and_then(Item::as_table_like)?;
    ["default", "index"].iter().any(|key| registry.get(key).is_some()).then(|| {
        redirect_finding(
            path,
            rules,
            "[registry] default or index in .cargo config replaces the crate registry".to_owned(),
        )
    })
}

fn alias_findings(document: &DocumentMut, path: &str, rules: &CargoConfigRules) -> Vec<Finding> {
    document.get("alias").and_then(Item::as_table_like).map_or_else(Vec::new, |aliases| {
        aliases
            .iter()
            .filter(|(name, _)| SHADOWED_COMMANDS.contains(name))
            .map(|(name, _)| alias_finding(name, path, rules))
            .collect()
    })
}

fn alias_finding(name: &str, path: &str, rules: &CargoConfigRules) -> Finding {
    redirect_finding(
        path,
        rules,
        format!("[alias] {name} shadows the cargo command {name}; use a new alias name"),
    )
}

fn flag_table_findings(
    document: &DocumentMut,
    path: &str,
    rules: &CargoConfigRules,
) -> Vec<Finding> {
    FLAG_TABLES
        .iter()
        .copied()
        .filter(|key| document.get(key).is_some())
        .map(|key| {
            Finding::new(
                rules.flags.clone(),
                path,
                0,
                format!(
                    "unexpected [{key}] table in .cargo config - build settings belong in Cargo.toml"
                ),
            )
        })
        .collect()
}

fn redirect_finding(path: &str, rules: &CargoConfigRules, message: String) -> Finding {
    Finding::new(rules.redirect.clone(), path, 0, message)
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

fn string_value<'a>(table_item: &'a Item, key: &str) -> Option<&'a str> {
    table_item
        .as_table_like()
        .and_then(|table| table.get(key))
        .and_then(Item::as_value)
        .and_then(Value::as_str)
}

fn raw_value(table_item: &Item, key: &str) -> Option<String> {
    table_item
        .as_table_like()
        .and_then(|table| table.get(key))
        .and_then(Item::as_value)
        .map(|value| value.as_str().map_or_else(|| value.to_string(), str::to_owned))
        .filter(|value| !value.is_empty())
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

fn rustdoc_override_finding(
    value: Option<&str>,
    path: &str,
    rules: &CargoConfigRules,
) -> Option<Finding> {
    match value {
        Some(rustdoc) if !rustdoc.is_empty() => Some(Finding::new(
            rules.wrapper.clone(),
            path,
            0,
            format!(
                "custom rustdoc override {rustdoc:?} - must not replace rustdoc via .cargo/config"
            ),
        )),
        Some(_) | None => None,
    }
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
