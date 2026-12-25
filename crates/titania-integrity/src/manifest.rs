use crate::{
    Change, Violation,
    rule::Rule,
    source::{is_rust, is_test_path},
    token_walk::{TEST_FOLDERS, folder_names, is_skipped_folder, resolve},
};
use std::collections::{BTreeMap, BTreeSet};
use toml_edit::{DocumentMut, Item, Table, TableLike, Value};

type Leaves = BTreeMap<String, String>;
type Pending<'a> = Vec<(String, &'a Item)>;

const SWITCHES: &str = "package.autotests package.autolib package.autobins package.autoexamples package.autobenches lib.test lib.doctest lib.harness lib.bench";
const TARGET_KINDS: &str = "test bin example bench";
const DEP_TABLES: &str =
    "dependencies dev-dependencies build-dependencies dev_dependencies build_dependencies";
const PROTECTED: &str = "project package.workspace package.links cargo-features package.metadata.kani package.metadata.dylint workspace.metadata.dylint workspace.metadata.cargo-kani";
const BUILD_KEYS: &str =
    "package.build lib.proc-macro lib.proc_macro lib.crate-type lib.crate_type";

const SWITCH_REASON: &str = "switches off or redirects test discovery, so restore the base value";
const TARGET_REASON: &str = "switches off a target's tests or harness, so restore the base value";
const FEATURES_REASON: &str =
    "gates a test behind required-features so it may never run, so remove the gate";
const PATH_REASON: &str =
    "redirects an existing test target to another file, so restore the base path";
const TAKEOVER_REASON: &str = "runs another file under a test name Cargo already finds by itself, so name the target after its own file under tests/ or benches/";
const MISPLACED_REASON: &str = "builds shipped code from a file outside this package's checked sources, so keep it in a .rs file under src";
const PROFILE_REASON: &str =
    "changes build settings the gate checks code under, so restore the base value";
const SWAP_REASON: &str = "swaps in other code for a dependency, so restore the base value";
const OTHER_REASON: &str = "changes a setting the gate depends on, so restore the base value";
const LINT_REASON: &str = "changes lint policy, so restore the base value";
const OUTSIDE_REASON: &str = "points a dependency outside the repository, so use a registry version or a path inside the repo";
const GIT_REASON: &str = "points a dependency at a git source, so use a registry version";
const RENAME_REASON: &str = "renames a crate through package, which can impersonate another crate, so depend on the real name";

struct Snapshot {
    doc: DocumentMut,
    leaves: Leaves,
}

struct Pair<'a> {
    path: &'a str,
    is_new: bool,
    before: Snapshot,
    after: Snapshot,
}

struct Unparsed;

#[must_use]
pub fn review(change: &Change<'_>) -> Vec<Violation> {
    let mut found: Vec<Violation> = build_script_violation(change).into_iter().collect();
    if is_manifest(change.path) {
        found.extend(manifest_violations(change));
    }
    found
}

#[must_use]
pub fn review_tree(changes: &[Change<'_>], unchanged: &[Change<'_>]) -> Vec<Violation> {
    let all = [changes, unchanged].concat();
    all.iter()
        .filter(|change| is_manifest(change.path))
        .flat_map(|manifest| {
            [custom_build_edits(manifest, changes), replaced_tests(manifest, &all)].concat()
        })
        .collect()
}

fn custom_build_edits(manifest: &Change<'_>, changes: &[Change<'_>]) -> Vec<Violation> {
    let scripts = [manifest.before, manifest.after].map(|text| {
        let leaves = before_snapshot(text).leaves;
        let script = leaves.get("package.build").and_then(|text| unquote(text))?;
        resolve(manifest.path, script).map(|parts| parts.join("/"))
    });
    changes
        .iter()
        .filter(|change| scripts.iter().flatten().any(|script| script == change.path))
        .filter(|change| change.before != change.after && build_script_violation(change).is_none())
        .map(|change| build_flag(change.path, change.path))
        .collect()
}

fn replaced_tests(manifest: &Change<'_>, files: &[Change<'_>]) -> Vec<Violation> {
    let before = before_snapshot(manifest.before).leaves;
    let after = before_snapshot(manifest.after).leaves;
    let replaces = |key: &String, value: &String| {
        let folder = match split_entry(key) {
            Some(("test", "path")) => "tests",
            Some(("bench", "path")) => "benches",
            _ => return false,
        };
        let resolved = |text: &str| resolve(manifest.path, text).map(|parts| parts.join("/"));
        let own = unquote(value).and_then(resolved);
        let name = entry_name(&after, key).map_or("", |name| name);
        [format!("{folder}/{name}.rs"), format!("{folder}/{name}/main.rs")]
            .iter()
            .filter_map(|file| resolved(file))
            .any(|file| own.as_ref() != Some(&file) && files.iter().any(|has| has.path == file))
    };
    after
        .iter()
        .filter(|(key, value)| before.get(*key) != Some(*value) && replaces(key, value))
        .map(|(key, _)| keyed(manifest.path, key, TAKEOVER_REASON))
        .collect()
}

fn listed(list: &str, item: &str) -> bool {
    list.split_whitespace().any(|part| part == item)
}

fn is_manifest(path: &str) -> bool {
    file_name(path).eq_ignore_ascii_case("cargo.toml")
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().map_or("", |name| name)
}

fn weaken(path: &str, message: String) -> Violation {
    Violation::new(Rule::ManifestWeakened, path, 0, message)
}

fn keyed(path: &str, key: &str, reason: &str) -> Violation {
    weaken(path, format!("`{key}` {reason}."))
}

fn build_script_violation(change: &Change<'_>) -> Option<Violation> {
    let in_code_dir = change.path.split('/').any(|part| part == "src" || part == "tests");
    let flagged = file_name(change.path).eq_ignore_ascii_case("build.rs") && !in_code_dir;
    (flagged && change.before != change.after).then(|| build_flag(change.path, change.path))
}

fn build_flag(path: &str, key: &str) -> Violation {
    let message = format!(
        "`{key}` runs code during the build that can rewrite what gets checked, so get approval first."
    );
    Violation::new(Rule::BuildCode, path, 0, message)
}

fn manifest_violations(change: &Change<'_>) -> Vec<Violation> {
    let Some(after_text) = change.after else {
        let message = format!(
            "{} is gone, so its crate and tests leave the gate; restore it or get approval.",
            change.path
        );
        return vec![weaken(change.path, message)];
    };
    let Ok(after) = parse(after_text) else {
        let message =
            format!("{} cannot be read as TOML, so its settings cannot be checked.", change.path);
        return vec![weaken(change.path, message)];
    };
    let pair = Pair {
        path: change.path,
        is_new: change.before.is_none(),
        before: before_snapshot(change.before),
        after,
    };
    [
        weakened(&pair),
        removed_targets(&pair),
        workspace_violations(&pair),
        dependency_violations(&pair),
        build_violations(&pair),
        new_manifest_violations(&pair),
        nested_workspace(&pair),
    ]
    .concat()
}

impl Snapshot {
    fn empty() -> Self {
        Self { doc: DocumentMut::new(), leaves: Leaves::new() }
    }
}

fn parse(text: &str) -> Result<Snapshot, Unparsed> {
    let doc = text.parse::<DocumentMut>().map_err(|_unparsed| Unparsed)?;
    Ok(Snapshot { leaves: flatten(doc.as_table()), doc })
}

fn before_snapshot(text: Option<&str>) -> Snapshot {
    match text.map(parse) {
        Some(Ok(snapshot)) => snapshot,
        Some(Err(_)) | None => Snapshot::empty(),
    }
}

fn flatten(table: &Table) -> Leaves {
    let mut leaves = Leaves::new();
    let mut pending = children("", table);
    while let Some((key, node)) = pending.pop() {
        let next = expand(key, node, &mut leaves);
        pending.extend(next);
    }
    leaves
}

fn join(prefix: &str, key: &str) -> String {
    if prefix.is_empty() { key.to_owned() } else { format!("{prefix}.{key}") }
}

fn children<'a>(prefix: &str, table: &'a dyn TableLike) -> Pending<'a> {
    table.iter().map(|(key, item)| (join(prefix, key), item)).collect()
}

fn entries(item: &Item) -> Vec<&dyn TableLike> {
    fn table_like(table: &impl TableLike) -> &dyn TableLike {
        table
    }
    match item {
        Item::ArrayOfTables(tables) => tables.iter().map(table_like).collect(),
        Item::Value(Value::Array(values)) => {
            values.iter().filter_map(Value::as_inline_table).map(table_like).collect()
        }
        _ => Vec::new(),
    }
}

fn expand<'a>(key: String, item: &'a Item, leaves: &mut Leaves) -> Pending<'a> {
    let entries = entries(item);
    if let Some(value) = item.as_value().filter(|_| entries.is_empty() && !item.is_inline_table()) {
        drop(leaves.insert(key, canon_value(value)));
        return Vec::new();
    }
    let named = |(index, table): (usize, &&'a dyn TableLike)| {
        children(&format!("{key}[{}]", entry_id(*table, index)), *table)
    };
    let table = item.as_table_like().map_or_else(Vec::new, |table| children(&key, table));
    entries.iter().enumerate().flat_map(named).chain(table).collect()
}

fn canon_value(value: &Value) -> String {
    match value {
        Value::Array(items) => {
            format!("[{}]", items.iter().map(canon_scalar).collect::<Vec<_>>().join(","))
        }
        other => canon_scalar(other),
    }
}

fn canon_scalar(value: &Value) -> String {
    match value {
        Value::String(text) => format!("{:?}", text.value()),
        Value::Integer(number) => number.value().to_string(),
        Value::Float(number) => number.value().to_string(),
        Value::Boolean(flag) => flag.value().to_string(),
        Value::Datetime(date) => date.value().to_string(),
        Value::Array(_) | Value::InlineTable(_) => value.to_string().trim().to_owned(),
    }
}

fn entry_id(table: &dyn TableLike, index: usize) -> String {
    let name = table.get("name").or_else(|| table.get("path")).and_then(Item::as_str);
    name.map_or_else(|| format!("#{index}"), str::to_owned)
}

fn entry_ids(snapshot: &Snapshot, kind: &str) -> Vec<String> {
    let entries = snapshot.doc.as_table().get(kind).map_or_else(Vec::new, entries);
    entries.iter().enumerate().map(|(index, table)| entry_id(*table, index)).collect()
}

fn under(key: &str, root: &str) -> bool {
    key == root || key.strip_prefix(root).is_some_and(|rest| rest.starts_with('.'))
}

fn split_entry(key: &str) -> Option<(&str, &str)> {
    let (head, field) = key.rsplit_once('.')?;
    let (kind, _) = head.split_once('[')?;
    Some((kind, field))
}

fn changed_keys(pair: &Pair<'_>) -> Vec<String> {
    let (before, after) = (&pair.before.leaves, &pair.after.leaves);
    let keys: BTreeSet<String> = before.keys().chain(after.keys()).cloned().collect();
    keys.into_iter().filter(|key| before.get(key) != after.get(key)).collect()
}

fn is_target_switch(key: &str, after: &Leaves) -> bool {
    let Some((kind, field)) = split_entry(key) else {
        return false;
    };
    let bench_harness_off =
        kind == "bench" && field == "harness" && after.get(key).is_some_and(|v| v == "false");
    listed(TARGET_KINDS, kind) && matches!(field, "test" | "harness") && !bench_harness_off
}

fn entry_survives(pair: &Pair<'_>, key: &str) -> bool {
    let head = key.rsplit_once('.').map_or("", |(head, _)| head);
    pair.after.leaves.keys().any(|after_key| under(after_key, head))
}

fn entry_reason(pair: &Pair<'_>, key: &str) -> Option<&'static str> {
    let (kind, field) = split_entry(key)?;
    let leaves = &pair.after.leaves;
    match (kind, field) {
        ("test", "required-features") if leaves.get(key).is_some_and(|v| v != "[]") => {
            Some(FEATURES_REASON)
        }
        ("test", "path") if pair.before.leaves.contains_key(key) && entry_survives(pair, key) => {
            Some(PATH_REASON)
        }
        _ => None,
    }
}

fn path_reason(pair: &Pair<'_>, key: &str) -> Option<&'static str> {
    let path = pair.after.leaves.get(key).and_then(|text| unquote(text))?;
    let folder = match split_entry(key) {
        Some(("test", "path")) => "tests",
        Some(("bench", "path")) => "benches",
        Some(("bin", "path")) => {
            return is_misplaced(pair.path, path, true).then_some(MISPLACED_REASON);
        }
        None if key == "lib.path" => {
            return is_misplaced(pair.path, path, false).then_some(MISPLACED_REASON);
        }
        _ => return None,
    };
    let name = entry_name(&pair.after.leaves, key).map_or("", |name| name);
    (!is_own_test_file(folder, name, path)).then_some(TAKEOVER_REASON)
}

fn entry_name<'a>(leaves: &'a Leaves, path_key: &str) -> Option<&'a str> {
    let (entry, _) = path_key.rsplit_once('.')?;
    leaves.get(&format!("{entry}.name")).and_then(|text| unquote(text))
}

fn is_misplaced(manifest: &str, path: &str, is_bin: bool) -> bool {
    let inside = resolve("", path).filter(|_| is_rust(path) && !path.starts_with(['/', '\\']));
    let Some(parts) = inside else { return true };
    let is_fuzz_bin = is_bin && folder_names(manifest).last() == Some(&"fuzz");
    let whole = [folder_names(manifest), parts.clone()].concat().join("/");
    let test_folder =
        parts.iter().take_while(|part| **part != "src").any(|part| TEST_FOLDERS.contains(part));
    parts.iter().any(|part| is_skipped_folder(part))
        || (!is_fuzz_bin && (test_folder || is_test_path(&whole)))
}

fn is_own_test_file(folder: &str, name: &str, path: &str) -> bool {
    let Some(parts) = resolve("", path).filter(|_| is_rust(path)) else { return false };
    let found_as = match parts.as_slice() {
        [root, file] if *root == folder => file.strip_suffix(".rs"),
        [root, found, "main.rs"] if *root == folder => Some(*found),
        [root, _, ..] => return *root == folder,
        _ => return false,
    };
    found_as.is_some_and(|found| found.replace('-', "_") == name.replace('-', "_"))
}

fn protected_reason(key: &str) -> Option<&'static str> {
    match key {
        key if under(key, "profile") => Some(PROFILE_REASON),
        key if under(key, "patch") || under(key, "replace") => Some(SWAP_REASON),
        key => PROTECTED.split_whitespace().any(|root| under(key, root)).then_some(OTHER_REASON),
    }
}

fn weak_reason(pair: &Pair<'_>, key: &str) -> Option<&'static str> {
    let lints = !pair.is_new && (under(key, "lints") || under(key, "workspace.lints"));
    let switch = listed(SWITCHES, key).then_some(SWITCH_REASON);
    let target = is_target_switch(key, &pair.after.leaves).then_some(TARGET_REASON);
    switch
        .or(target)
        .or_else(|| entry_reason(pair, key))
        .or_else(|| path_reason(pair, key))
        .or_else(|| protected_reason(key))
        .or_else(|| lints.then_some(LINT_REASON))
}

fn weakened(pair: &Pair<'_>) -> Vec<Violation> {
    let hits = changed_keys(pair).into_iter();
    hits.filter_map(|key| weak_reason(pair, &key).map(|reason| keyed(pair.path, &key, reason)))
        .collect()
}

fn missing_from(earlier: &[String], later: &[String]) -> Vec<String> {
    earlier.iter().filter(|item| !later.contains(item)).cloned().collect()
}

fn removed_targets(pair: &Pair<'_>) -> Vec<Violation> {
    let gone = missing_from(&entry_ids(&pair.before, "test"), &entry_ids(&pair.after, "test"));
    gone.iter()
        .map(|id| {
            keyed(pair.path, &format!("test[{id}]"), "removes a test target, so restore its entry")
        })
        .collect()
}

fn list_items(snapshot: &Snapshot, key: &str) -> Vec<String> {
    let array = snapshot
        .doc
        .as_table()
        .get("workspace")
        .and_then(|item| item.get(key))
        .and_then(Item::as_array);
    array.map_or_else(Vec::new, |items| {
        items.iter().filter_map(Value::as_str).map(str::to_owned).collect()
    })
}

fn workspace_violations(pair: &Pair<'_>) -> Vec<Violation> {
    let (before, after) = (&pair.before, &pair.after);
    let members = missing_from(&list_items(before, "members"), &list_items(after, "members"));
    let excludes = missing_from(&list_items(after, "exclude"), &list_items(before, "exclude"));
    let defaults =
        missing_from(&list_items(before, "default-members"), &list_items(after, "default-members"));
    let member_hits = members.into_iter().map(|item| {
        format!(
            "`workspace.members` drops `{item}`, so that crate leaves the gate; keep it listed."
        )
    });
    let exclude_hits = excludes.into_iter().map(|item| {
        format!("`workspace.exclude` excludes `{item}`, so that crate leaves the gate; remove it.")
    });
    let default_hits = defaults
        .into_iter()
        .map(|item| format!("`workspace.default-members` drops `{item}`; keep it listed."));
    member_hits
        .chain(exclude_hits)
        .chain(default_hits)
        .map(|message| weaken(pair.path, message))
        .collect()
}

fn dependency_field(key: &str) -> Option<&str> {
    let mut parts = key.rsplitn(3, '.');
    let field = parts.next()?;
    let _name = parts.next()?;
    let table = parts.next()?.rsplit('.').next()?;
    listed(DEP_TABLES, table).then_some(field)
}

fn unquote(text: &str) -> Option<&str> {
    text.strip_prefix('"')?.strip_suffix('"')
}

fn escapes_repo(manifest: &str, dependency: &str) -> bool {
    dependency.starts_with(['/', '\\']) || resolve(manifest, dependency).is_none()
}

fn dependency_reason(pair: &Pair<'_>, key: &str) -> Option<&'static str> {
    let leaves = &pair.after.leaves;
    match dependency_field(key)? {
        "path"
            if leaves
                .get(key)
                .and_then(|value| unquote(value))
                .is_some_and(|dep| escapes_repo(pair.path, dep)) =>
        {
            Some(OUTSIDE_REASON)
        }
        "git" if leaves.contains_key(key) => Some(GIT_REASON),
        "package" if leaves.contains_key(key) => Some(RENAME_REASON),
        _ => None,
    }
}

fn dependency_violations(pair: &Pair<'_>) -> Vec<Violation> {
    let hits = changed_keys(pair).into_iter();
    hits.filter_map(|key| {
        dependency_reason(pair, &key).map(|reason| keyed(pair.path, &key, reason))
    })
    .collect()
}

fn has_proc_macro_type(value: Option<&String>) -> bool {
    value.is_some_and(|text| text.contains("\"proc-macro\""))
}

fn build_trigger(pair: &Pair<'_>, key: &str) -> bool {
    let before = pair.before.leaves.get(key);
    let after = pair.after.leaves.get(key);
    match key {
        "package.build" => before != after,
        "lib.crate-type" | "lib.crate_type" => {
            has_proc_macro_type(after) && !has_proc_macro_type(before)
        }
        _ => after.is_some_and(|v| v == "true") && before.is_none_or(|v| v != "true"),
    }
}

fn build_violations(pair: &Pair<'_>) -> Vec<Violation> {
    let keys = BUILD_KEYS.split_whitespace().filter(|key| build_trigger(pair, key));
    keys.map(|key| build_flag(pair.path, key)).collect()
}

fn new_manifest_violations(pair: &Pair<'_>) -> Vec<Violation> {
    if !pair.is_new {
        return Vec::new();
    }
    let leaves = &pair.after.leaves;
    let inherits = leaves.get("lints.workspace").is_some_and(|v| v == "true");
    let is_crate = leaves.keys().any(|key| under(key, "package"));
    let policy = leaves.keys().any(|key| under(key, "workspace.lints"));
    let mut messages = Vec::new();
    if policy {
        messages.push(
            "`workspace.lints` sets lint policy in a new manifest, so remove it or get approval.",
        );
    }
    if is_crate && !inherits {
        messages.push("`lints.workspace` must be true in a new crate, so it inherits the workspace lint policy.");
    }
    messages.into_iter().map(|message| weaken(pair.path, message.to_owned())).collect()
}

fn nested_workspace(pair: &Pair<'_>) -> Vec<Violation> {
    let has = |snapshot: &Snapshot| snapshot.doc.as_table().contains_key("workspace");
    let nested = !folder_names(pair.path).is_empty() && has(&pair.after) && !has(&pair.before);
    let message = "`workspace` in a nested manifest takes this crate out of the checked workspace, so remove it.";
    nested.then(|| weaken(pair.path, message.to_owned())).into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::{review, review_tree};
    use crate::{Change, Rule, Violation};

    fn run(path: &str, before: Option<&str>, after: Option<&str>) -> Vec<Violation> {
        review(&Change { path, before, after })
    }

    fn weak(key: &str, reason: &str) -> Violation {
        Violation::new(Rule::ManifestWeakened, "Cargo.toml", 0, format!("`{key}` {reason}."))
    }

    const BASE: &str = "[package]\nname = \"a\"\nversion = \"1.0.0\"\n";

    #[test]
    fn switching_package_test_discovery_off_is_flagged() {
        let after = "[package]\nname = \"a\"\nautotests = false\n";
        assert_eq!(
            run("Cargo.toml", Some(BASE), Some(after)),
            vec![weak(
                "package.autotests",
                "switches off or redirects test discovery, so restore the base value"
            )]
        );
    }

    #[test]
    fn switching_lib_test_off_is_flagged() {
        let before = "[lib]\ntest = true\n";
        let after = "[lib]\ntest = false\n";
        assert_eq!(
            run("crates/a/Cargo.toml", Some(before), Some(after)),
            vec![Violation::new(
                Rule::ManifestWeakened,
                "crates/a/Cargo.toml",
                0,
                "`lib.test` switches off or redirects test discovery, so restore the base value.",
            )]
        );
    }

    #[test]
    fn profile_change_names_the_exact_key() {
        let before = "[profile.test]\ndebug-assertions = true\n";
        let after = "[profile.test]\ndebug-assertions = false\n";
        assert_eq!(
            run("Cargo.toml", Some(before), Some(after)),
            vec![weak(
                "profile.test.debug-assertions",
                "changes build settings the gate checks code under, so restore the base value"
            )]
        );
    }

    #[test]
    fn dotted_profile_key_is_flagged() {
        let after = "profile.release.opt-level = 0\n";
        assert_eq!(
            run("Cargo.toml", None, Some(after)),
            vec![weak(
                "profile.release.opt-level",
                "changes build settings the gate checks code under, so restore the base value"
            )]
        );
    }

    #[test]
    fn test_entry_switched_off_is_flagged() {
        let before = "[[test]]\nname = \"smoke\"\npath = \"tests/smoke.rs\"\n";
        let after = "[[test]]\nname = \"smoke\"\npath = \"tests/smoke.rs\"\ntest = false\n";
        assert_eq!(
            run("Cargo.toml", Some(before), Some(after)),
            vec![weak(
                "test[smoke].test",
                "switches off a target's tests or harness, so restore the base value"
            )]
        );
    }

    #[test]
    fn new_bin_with_harness_off_is_flagged() {
        let after = "[[bin]]\nname = \"tool\"\npath = \"src/main.rs\"\nharness = false\n";
        assert_eq!(
            run("Cargo.toml", None, Some(after)),
            vec![weak(
                "bin[tool].harness",
                "switches off a target's tests or harness, so restore the base value"
            )]
        );
    }

    #[test]
    fn bench_with_test_off_is_flagged() {
        let after = "[[bench]]\nname = \"speed\"\ntest = false\n";
        assert_eq!(
            run("Cargo.toml", None, Some(after)),
            vec![weak(
                "bench[speed].test",
                "switches off a target's tests or harness, so restore the base value"
            )]
        );
    }

    #[test]
    fn bench_harness_off_for_criterion_is_not_flagged() {
        let after = "[[bench]]\nname = \"speed\"\nharness = false\n";
        assert_eq!(run("Cargo.toml", Some(BASE), Some(after)), Vec::new());
    }

    #[test]
    fn test_entry_gaining_required_features_is_flagged() {
        let before = "[[test]]\nname = \"smoke\"\n";
        let after = "[[test]]\nname = \"smoke\"\nrequired-features = [\"slow\"]\n";
        assert_eq!(
            run("Cargo.toml", Some(before), Some(after)),
            vec![weak(
                "test[smoke].required-features",
                "gates a test behind required-features so it may never run, so remove the gate"
            )]
        );
    }

    #[test]
    fn removed_test_entry_is_flagged() {
        let before = "[[test]]\nname = \"smoke\"\npath = \"tests/smoke.rs\"\n";
        assert_eq!(
            run("Cargo.toml", Some(before), Some(BASE)),
            vec![Violation::new(
                Rule::ManifestWeakened,
                "Cargo.toml",
                0,
                "`test[smoke]` removes a test target, so restore its entry."
            )]
        );
    }

    #[test]
    fn test_entry_path_change_is_flagged() {
        let before = "[[test]]\nname = \"smoke\"\npath = \"tests/smoke.rs\"\n";
        let after = "[[test]]\nname = \"smoke\"\npath = \"tests/empty.rs\"\n";
        assert_eq!(
            run("Cargo.toml", Some(before), Some(after)),
            vec![weak(
                "test[smoke].path",
                "redirects an existing test target to another file, so restore the base path"
            )]
        );
    }

    #[test]
    fn patch_section_is_flagged_by_exact_key() {
        let after = "[patch.crates-io]\nserde = { path = \"../evil\" }\n";
        assert_eq!(
            run("Cargo.toml", Some(BASE), Some(&format!("{BASE}{after}"))),
            vec![weak(
                "patch.crates-io.serde.path",
                "swaps in other code for a dependency, so restore the base value"
            )]
        );
    }

    #[test]
    fn removed_workspace_member_is_flagged() {
        let before = "[workspace]\nmembers = [\"a\", \"b\"]\n";
        let after = "[workspace]\nmembers = [\"a\"]\n";
        assert_eq!(
            run("Cargo.toml", Some(before), Some(after)),
            vec![Violation::new(
                Rule::ManifestWeakened,
                "Cargo.toml",
                0,
                "`workspace.members` drops `b`, so that crate leaves the gate; keep it listed.",
            )]
        );
    }

    #[test]
    fn added_workspace_exclude_is_flagged() {
        let before = "[workspace]\nmembers = [\"a\"]\n";
        let after = "[workspace]\nmembers = [\"a\"]\nexclude = [\"b\"]\n";
        assert_eq!(
            run("Cargo.toml", Some(before), Some(after)),
            vec![Violation::new(
                Rule::ManifestWeakened,
                "Cargo.toml",
                0,
                "`workspace.exclude` excludes `b`, so that crate leaves the gate; remove it.",
            )]
        );
    }

    #[test]
    fn removed_default_member_is_flagged() {
        let before = "[workspace]\ndefault-members = [\"a\", \"b\"]\n";
        let after = "[workspace]\ndefault-members = [\"a\"]\n";
        assert_eq!(
            run("Cargo.toml", Some(before), Some(after)),
            vec![Violation::new(
                Rule::ManifestWeakened,
                "Cargo.toml",
                0,
                "`workspace.default-members` drops `b`; keep it listed.",
            )]
        );
    }

    #[test]
    fn lint_policy_change_in_existing_manifest_is_flagged() {
        let after = "[package]\nname = \"a\"\n[lints.rust]\nunsafe_code = \"allow\"\n";
        assert_eq!(
            run("crates/a/Cargo.toml", Some(BASE), Some(after)),
            vec![Violation::new(
                Rule::ManifestWeakened,
                "crates/a/Cargo.toml",
                0,
                "`lints.rust.unsafe_code` changes lint policy, so restore the base value.",
            )]
        );
    }

    #[test]
    fn workspace_lint_removal_is_flagged() {
        let before =
            "[workspace]\nmembers = []\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n";
        let after = "[workspace]\nmembers = []\n";
        assert_eq!(
            run("Cargo.toml", Some(before), Some(after)),
            vec![Violation::new(
                Rule::ManifestWeakened,
                "Cargo.toml",
                0,
                "`workspace.lints.rust.unsafe_code` changes lint policy, so restore the base value.",
            )]
        );
    }

    #[test]
    fn new_crate_without_inherited_lints_is_flagged() {
        assert_eq!(
            run("crates/b/Cargo.toml", None, Some(BASE)),
            vec![Violation::new(
                Rule::ManifestWeakened,
                "crates/b/Cargo.toml",
                0,
                "`lints.workspace` must be true in a new crate, so it inherits the workspace lint policy.",
            )]
        );
    }

    #[test]
    fn links_key_change_is_flagged() {
        let after = "[package]\nname = \"a\"\nlinks = \"ssl\"\n";
        assert_eq!(
            run("Cargo.toml", Some(BASE), Some(after)),
            vec![weak(
                "package.links",
                "changes a setting the gate depends on, so restore the base value"
            )]
        );
    }

    #[test]
    fn cargo_features_change_is_flagged() {
        let after = "cargo-features = [\"edition2024\"]\n";
        assert_eq!(
            run("Cargo.toml", None, Some(after)),
            vec![weak(
                "cargo-features",
                "changes a setting the gate depends on, so restore the base value"
            )]
        );
    }

    #[test]
    fn metadata_kani_change_is_flagged() {
        let after = "[package]\nname = \"a\"\n[package.metadata.kani]\nunwind = 1\n";
        assert_eq!(
            run("crates/a/Cargo.toml", Some(BASE), Some(after)),
            vec![Violation::new(
                Rule::ManifestWeakened,
                "crates/a/Cargo.toml",
                0,
                "`package.metadata.kani.unwind` changes a setting the gate depends on, so restore the base value.",
            )]
        );
    }

    #[test]
    fn dependency_path_outside_repo_is_flagged() {
        let after = "[dependencies]\nevil = { path = \"../../../../outside\" }\n";
        assert_eq!(
            run("crates/a/Cargo.toml", Some(BASE), Some(&format!("{BASE}{after}"))),
            vec![Violation::new(
                Rule::ManifestWeakened,
                "crates/a/Cargo.toml",
                0,
                "`dependencies.evil.path` points a dependency outside the repository, so use a registry version or a path inside the repo.",
            )]
        );
    }

    #[test]
    fn absolute_dependency_path_is_flagged() {
        let after = "[dev-dependencies.evil]\npath = \"/tmp/evil\"\n";
        assert_eq!(
            run("Cargo.toml", Some(BASE), Some(&format!("{BASE}{after}"))),
            vec![Violation::new(
                Rule::ManifestWeakened,
                "Cargo.toml",
                0,
                "`dev-dependencies.evil.path` points a dependency outside the repository, so use a registry version or a path inside the repo.",
            )]
        );
    }

    #[test]
    fn target_specific_dependency_path_outside_is_flagged() {
        let after = "[target.'cfg(unix)'.dependencies]\nevil = { path = \"/opt/evil\" }\n";
        assert_eq!(
            run("Cargo.toml", Some(BASE), Some(&format!("{BASE}{after}"))),
            vec![Violation::new(
                Rule::ManifestWeakened,
                "Cargo.toml",
                0,
                "`target.cfg(unix).dependencies.evil.path` points a dependency outside the repository, so use a registry version or a path inside the repo.",
            )]
        );
    }

    #[test]
    fn dependency_git_source_is_flagged() {
        let before = "[dependencies]\nfoo = \"1\"\n";
        let after = "[dependencies]\nfoo = { git = \"https://example.com/foo\" }\n";
        assert_eq!(
            run("Cargo.toml", Some(before), Some(after)),
            vec![Violation::new(
                Rule::ManifestWeakened,
                "Cargo.toml",
                0,
                "`dependencies.foo.git` points a dependency at a git source, so use a registry version.",
            )]
        );
    }

    #[test]
    fn dependency_package_rename_is_flagged() {
        let before = "[dependencies]\nserde = \"1\"\n";
        let after = "[dependencies]\nserde = { version = \"1\", package = \"serde_evil\" }\n";
        assert_eq!(
            run("Cargo.toml", Some(before), Some(after)),
            vec![Violation::new(
                Rule::ManifestWeakened,
                "Cargo.toml",
                0,
                "`dependencies.serde.package` renames a crate through package, which can impersonate another crate, so depend on the real name.",
            )]
        );
    }

    #[test]
    fn unparseable_manifest_is_flagged() {
        assert_eq!(
            run("crates/a/Cargo.toml", Some(BASE), Some("[package\nname =")),
            vec![Violation::new(
                Rule::ManifestWeakened,
                "crates/a/Cargo.toml",
                0,
                "crates/a/Cargo.toml cannot be read as TOML, so its settings cannot be checked.",
            )]
        );
    }

    #[test]
    fn uppercase_manifest_name_is_still_checked() {
        let before = "[profile.dev]\nopt-level = 1\n";
        let after = "[profile.dev]\nopt-level = 0\n";
        assert_eq!(
            run("crates/a/CARGO.toml", Some(before), Some(after)),
            vec![Violation::new(
                Rule::ManifestWeakened,
                "crates/a/CARGO.toml",
                0,
                "`profile.dev.opt-level` changes build settings the gate checks code under, so restore the base value.",
            )]
        );
    }

    #[test]
    fn new_build_script_outside_src_is_flagged() {
        assert_eq!(
            run("crates/a/build.rs", None, Some("fn main() {}\n")),
            vec![Violation::new(
                Rule::BuildCode,
                "crates/a/build.rs",
                0,
                "`crates/a/build.rs` runs code during the build that can rewrite what gets checked, so get approval first.",
            )]
        );
    }

    #[test]
    fn build_script_under_src_or_tests_is_not_flagged() {
        assert_eq!(run("crates/a/src/build.rs", None, Some("fn x() {}\n")), Vec::new());
        assert_eq!(run("crates/a/tests/build.rs", None, Some("fn x() {}\n")), Vec::new());
    }

    #[test]
    fn package_build_key_is_flagged() {
        let after = "[package]\nname = \"a\"\nbuild = \"gen.rs\"\n";
        assert_eq!(
            run("crates/a/Cargo.toml", Some(BASE), Some(after)),
            vec![Violation::new(
                Rule::BuildCode,
                "crates/a/Cargo.toml",
                0,
                "`package.build` runs code during the build that can rewrite what gets checked, so get approval first.",
            )]
        );
    }

    #[test]
    fn lib_proc_macro_turned_on_is_flagged() {
        let after = "[lib]\nproc-macro = true\n";
        assert_eq!(
            run("crates/a/Cargo.toml", None, Some(after)),
            vec![Violation::new(
                Rule::BuildCode,
                "crates/a/Cargo.toml",
                0,
                "`lib.proc-macro` runs code during the build that can rewrite what gets checked, so get approval first.",
            )]
        );
    }

    #[test]
    fn lib_crate_type_gaining_proc_macro_is_flagged() {
        let before = "[lib]\ncrate-type = [\"rlib\"]\n";
        let after = "[lib]\ncrate-type = [\"rlib\", \"proc-macro\"]\n";
        assert_eq!(
            run("crates/a/Cargo.toml", Some(before), Some(after)),
            vec![Violation::new(
                Rule::BuildCode,
                "crates/a/Cargo.toml",
                0,
                "`lib.crate-type` runs code during the build that can rewrite what gets checked, so get approval first.",
            )]
        );
    }

    #[test]
    fn reformatting_comments_and_key_order_are_not_flagged() {
        let before = "[package]\nname = \"a\"\n[profile.release]\nopt-level = 3\nlto = true\n";
        let after =
            "# tuned\n[profile.release]\nlto   =   true\n\nopt-level = 3\n[package]\nname = 'a'\n";
        assert_eq!(run("Cargo.toml", Some(before), Some(after)), Vec::new());
    }

    #[test]
    fn registry_dependency_addition_and_bump_are_not_flagged() {
        let before = "[dependencies]\nserde = \"1.0.100\"\n";
        let after = "[dependencies]\nserde = \"1.0.200\"\nrand = { version = \"0.8\", features = [\"std\"] }\n";
        assert_eq!(run("crates/a/Cargo.toml", Some(before), Some(after)), Vec::new());
    }

    #[test]
    fn inside_repo_path_dependency_is_not_flagged() {
        let after = "[dependencies]\nsibling = { path = \"../b\" }\n";
        assert_eq!(
            run("crates/a/Cargo.toml", Some(BASE), Some(&format!("{BASE}{after}"))),
            Vec::new()
        );
        let root_after = "[dependencies]\nlocal = { path = \"crates/c\" }\n";
        assert_eq!(run("Cargo.toml", None, Some(root_after)), Vec::new());
    }

    #[test]
    fn removing_a_dependency_is_not_flagged() {
        let before = "[dependencies]\nserde = \"1\"\nrand = \"0.8\"\n";
        let after = "[dependencies]\nserde = \"1\"\n";
        assert_eq!(run("Cargo.toml", Some(before), Some(after)), Vec::new());
    }

    #[test]
    fn adding_workspace_member_and_normal_bin_are_not_flagged() {
        let before = "[workspace]\nmembers = [\"a\"]\n";
        let after = "[workspace]\nmembers = [\"a\", \"b\"]\n[[bin]]\nname = \"tool\"\npath = \"src/main.rs\"\n";
        assert_eq!(run("Cargo.toml", Some(before), Some(after)), Vec::new());
    }

    #[test]
    fn description_and_keywords_edits_are_not_flagged() {
        let before = "[package]\nname = \"a\"\ndescription = \"old\"\nkeywords = [\"x\"]\n";
        let after = "[package]\nname = \"a\"\ndescription = \"new\"\nkeywords = [\"y\", \"z\"]\n";
        assert_eq!(run("crates/a/Cargo.toml", Some(before), Some(after)), Vec::new());
    }

    #[test]
    fn new_crate_with_inherited_lints_is_not_flagged() {
        let after = "[package]\nname = \"b\"\n[lints]\nworkspace = true\n";
        assert_eq!(run("crates/b/Cargo.toml", None, Some(after)), Vec::new());
    }

    #[test]
    fn new_test_entry_without_switches_is_not_flagged() {
        let after =
            "[[test]]\nname = \"smoke\"\npath = \"tests/smoke.rs\"\nrequired-features = []\n";
        assert_eq!(run("Cargo.toml", Some(BASE), Some(&format!("{BASE}{after}"))), Vec::new());
    }

    #[test]
    fn deleted_manifest_is_flagged() {
        assert_eq!(
            run("crates/a/Cargo.toml", Some(BASE), None),
            vec![Violation::new(
                Rule::ManifestWeakened,
                "crates/a/Cargo.toml",
                0,
                "crates/a/Cargo.toml is gone, so its crate and tests leave the gate; restore it or get approval.",
            )]
        );
    }

    const TAKEOVER: &str = "runs another file under a test name Cargo already finds by itself, so name the target after its own file under tests/ or benches/";
    const MISPLACED: &str = "builds shipped code from a file outside this package's checked sources, so keep it in a .rs file under src";

    fn added(text: &str) -> Vec<Violation> {
        run("Cargo.toml", Some(BASE), Some(&format!("{text}\n{BASE}")))
    }

    #[test]
    fn new_test_entry_that_takes_over_a_found_target_is_flagged() {
        for path in ["tests/empty.rs", "tests/empty/main.rs", "src/empty.rs", "tests/smoke.txt"] {
            for kind in ["test", "bench"] {
                let path =
                    if kind == "bench" { path.replace("tests", "benches") } else { path.into() };
                let entry = format!("{kind} = [{{ name = \"smoke\", path = \"{path}\" }}]");
                assert_eq!(added(&entry), vec![weak(&format!("{kind}[smoke].path"), TAKEOVER)]);
            }
        }
    }

    #[test]
    fn new_test_entry_with_its_own_file_is_clean() {
        for path in ["tests/my_api.rs", "tests/my-api/main.rs", "tests/api/suite.rs"] {
            let entry = format!("test = [{{ name = \"my-api\", path = \"{path}\" }}]");
            assert_eq!(added(&entry), Vec::new());
        }
    }

    #[test]
    fn inline_test_entries_get_the_same_checks() {
        assert_eq!(
            added("test = [{ name = \"smoke\", harness = false }]"),
            vec![weak(
                "test[smoke].harness",
                "switches off a target's tests or harness, so restore the base value"
            )]
        );
        let before = format!("test = [{{ name = \"smoke\" }}]\n{BASE}");
        assert_eq!(
            run("Cargo.toml", Some(&before), Some(BASE)),
            vec![weak("test[smoke]", "removes a test target, so restore its entry")]
        );
    }

    #[test]
    fn shipped_target_built_from_an_unchecked_file_is_flagged() {
        for path in [
            "tests/evil.rs",
            "src/../examples/evil.rs",
            "fixtures/evil.rs",
            "target/evil.rs",
            ".x/evil.rs",
            "../other/src/lib.rs",
            "/tmp/evil.rs",
            "src/evil.txt",
        ] {
            assert_eq!(
                added(&format!("lib = {{ path = \"{path}\" }}")),
                vec![weak("lib.path", MISPLACED)]
            );
            assert_eq!(
                added(&format!("bin = [{{ name = \"a\", path = \"{path}\" }}]")),
                vec![weak("bin[a].path", MISPLACED)]
            );
        }
    }

    #[test]
    fn ordinary_shipped_targets_are_clean() {
        for path in ["src/lib.rs", "lib.rs", "src/tests/lib.rs", "src/bin/tool/main.rs"] {
            assert_eq!(added(&format!("lib = {{ path = \"{path}\" }}")), Vec::new());
        }
        let fuzz = "[[bin]]\nname = \"a\"\npath = \"fuzz_targets/a.rs\"\n";
        assert_eq!(run("fuzz/Cargo.toml", Some(""), Some(fuzz)), Vec::new());
    }

    #[test]
    fn library_in_a_crate_folder_the_scanners_skip_is_flagged() {
        assert_eq!(
            run("crates/fuzz/Cargo.toml", Some(""), Some("[lib]\npath = \"lib.rs\"\n")),
            vec![Violation::new(
                Rule::ManifestWeakened,
                "crates/fuzz/Cargo.toml",
                0,
                format!("`lib.path` {MISPLACED}."),
            )]
        );
    }

    #[test]
    fn nested_workspace_is_flagged_and_a_root_workspace_is_not() {
        let crate_text = "[package]\nname = \"b\"\n[lints]\nworkspace = true\n[workspace]\n";
        let nested = Violation::new(
            Rule::ManifestWeakened,
            "crates/b/Cargo.toml",
            0,
            "`workspace` in a nested manifest takes this crate out of the checked workspace, so remove it.",
        );
        assert_eq!(run("crates/b/Cargo.toml", None, Some(crate_text)), vec![nested.clone()]);
        assert_eq!(
            run(
                "crates/b/Cargo.toml",
                Some(&crate_text.replace("[workspace]\n", "")),
                Some(crate_text)
            ),
            vec![nested]
        );
        assert_eq!(run("crates/b/Cargo.toml", Some(crate_text), Some(crate_text)), Vec::new());
        assert_eq!(run("Cargo.toml", None, Some(crate_text)), Vec::new());
    }

    #[test]
    fn old_spellings_of_cargo_keys_are_checked() {
        let other = "changes a setting the gate depends on, so restore the base value";
        assert_eq!(added("project = { name = \"a\" }"), vec![weak("project.name", other)]);
        assert_eq!(
            added("dev_dependencies = { evil = { path = \"/tmp/evil\" } }"),
            vec![weak(
                "dev_dependencies.evil.path",
                "points a dependency outside the repository, so use a registry version or a path inside the repo"
            )]
        );
    }

    fn file<'a>(path: &'a str, before: Option<&'a str>, after: Option<&'a str>) -> Change<'a> {
        Change { path, before, after }
    }

    #[test]
    fn edit_of_a_custom_build_script_is_flagged() {
        let text = Some("[package]\nbuild = \"src/gen.rs\"\n");
        let manifest = file("crates/a/Cargo.toml", text, text);
        let script = file("crates/a/src/gen.rs", Some("fn main() {}"), Some("fn main() { x() }"));
        let other = file("crates/a/src/lib.rs", Some("fn a() {}"), Some("fn b() {}"));
        assert_eq!(
            review_tree(&[script, other], &[manifest]),
            vec![Violation::new(
                Rule::BuildCode,
                "crates/a/src/gen.rs",
                0,
                "`crates/a/src/gen.rs` runs code during the build that can rewrite what gets checked, so get approval first.",
            )]
        );
        assert_eq!(review_tree(&[other], &[manifest, script]), Vec::new());
    }

    #[test]
    fn new_test_entry_with_the_name_of_an_existing_test_file_is_flagged() {
        let entry = "[[test]]\nname = \"smoke\"\npath = \"tests/other/suite.rs\"\n";
        let manifest = file("crates/a/Cargo.toml", Some(""), Some(entry));
        let old = file("crates/a/tests/smoke.rs", Some("a"), Some("a"));
        let elsewhere = file("crates/b/tests/smoke.rs", Some("a"), Some("a"));
        assert_eq!(
            review_tree(&[manifest], &[old]),
            vec![Violation::new(
                Rule::ManifestWeakened,
                "crates/a/Cargo.toml",
                0,
                format!("`test[smoke].path` {TAKEOVER}."),
            )]
        );
        assert_eq!(review_tree(&[manifest], &[elsewhere]), Vec::new());
        assert_eq!(
            review_tree(&[file(manifest.path, Some(entry), Some(entry))], &[old]),
            Vec::new()
        );
    }
}
