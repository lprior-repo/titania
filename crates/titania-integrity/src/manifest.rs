use crate::{Change, Violation, rule::Rule};
use std::collections::{BTreeMap, BTreeSet};
use toml_edit::{DocumentMut, InlineTable, Item, Table, Value};

type Leaves = BTreeMap<String, String>;
type Pending<'a> = Vec<(String, Node<'a>)>;

const SWITCHES: &str = "package.autotests package.autobins package.autoexamples package.autobenches lib.test lib.doctest lib.harness lib.bench";
const TARGET_KINDS: &str = "test bin example bench";
const DEP_TABLES: &str = "dependencies dev-dependencies build-dependencies";
const PROTECTED: &str = "package.links cargo-features package.metadata.kani package.metadata.dylint workspace.metadata.dylint workspace.metadata.cargo-kani";
const BUILD_KEYS: &str = "package.build lib.proc-macro lib.proc_macro lib.crate-type";

const SWITCH_REASON: &str = "switches off or redirects test discovery, so restore the base value";
const TARGET_REASON: &str = "switches off a target's tests or harness, so restore the base value";
const FEATURES_REASON: &str =
    "gates a test behind required-features so it may never run, so remove the gate";
const PATH_REASON: &str =
    "redirects an existing test target to another file, so restore the base path";
const PROFILE_REASON: &str =
    "changes build settings the gate checks code under, so restore the base value";
const SWAP_REASON: &str = "swaps in other code for a dependency, so restore the base value";
const OTHER_REASON: &str = "changes a setting the gate depends on, so restore the base value";
const LINT_REASON: &str = "changes lint policy, so restore the base value";
const OUTSIDE_REASON: &str = "points a dependency outside the repository, so use a registry version or a path inside the repo";
const GIT_REASON: &str = "points a dependency at a git source, so use a registry version";
const RENAME_REASON: &str = "renames a crate through package, which can impersonate another crate, so depend on the real name";

#[derive(Clone, Copy)]
enum Node<'a> {
    Item(&'a Item),
    Value(&'a Value),
}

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
    if file_name(change.path).eq_ignore_ascii_case("cargo.toml") {
        found.extend(manifest_violations(change));
    }
    found
}

fn listed(list: &str, item: &str) -> bool {
    list.split_whitespace().any(|part| part == item)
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
        return Vec::new();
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

fn children<'a>(prefix: &str, table: &'a Table) -> Pending<'a> {
    table.iter().map(|(key, item)| (join(prefix, key), Node::Item(item))).collect()
}

fn inline_children<'a>(prefix: &str, table: &'a InlineTable) -> Pending<'a> {
    table.iter().map(|(key, value)| (join(prefix, key), Node::Value(value))).collect()
}

fn entry_children<'a>(key: &str, entries: &'a toml_edit::ArrayOfTables) -> Pending<'a> {
    let named = |(index, table): (usize, &'a Table)| {
        children(&format!("{key}[{}]", entry_id(table, index)), table)
    };
    entries.iter().enumerate().flat_map(named).collect()
}

fn expand<'a>(key: String, node: Node<'a>, leaves: &mut Leaves) -> Pending<'a> {
    match node {
        Node::Item(Item::Table(table)) => children(&key, table),
        Node::Item(Item::ArrayOfTables(entries)) => entry_children(&key, entries),
        Node::Item(Item::Value(Value::InlineTable(table)))
        | Node::Value(Value::InlineTable(table)) => inline_children(&key, table),
        Node::Item(Item::Value(value)) | Node::Value(value) => {
            drop(leaves.insert(key, canon_value(value)));
            Vec::new()
        }
        Node::Item(Item::None) => Vec::new(),
    }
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

fn entry_id(table: &Table, index: usize) -> String {
    let name = table.get("name").or_else(|| table.get("path")).and_then(Item::as_str);
    name.map_or_else(|| format!("#{index}"), str::to_owned)
}

fn entry_ids(snapshot: &Snapshot, kind: &str) -> Vec<String> {
    let entries = snapshot.doc.as_table().get(kind).and_then(Item::as_array_of_tables);
    entries.map_or_else(Vec::new, |entries| {
        entries.iter().enumerate().map(|(index, table)| entry_id(table, index)).collect()
    })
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

fn protected_reason(key: &str) -> Option<&'static str> {
    if under(key, "profile") {
        Some(PROFILE_REASON)
    } else if under(key, "patch") || under(key, "replace") {
        Some(SWAP_REASON)
    } else if PROTECTED.split_whitespace().any(|root| under(key, root)) {
        Some(OTHER_REASON)
    } else {
        None
    }
}

fn weak_reason(pair: &Pair<'_>, key: &str) -> Option<&'static str> {
    let lints = !pair.is_new && (under(key, "lints") || under(key, "workspace.lints"));
    let switch = listed(SWITCHES, key).then_some(SWITCH_REASON);
    let target = is_target_switch(key, &pair.after.leaves).then_some(TARGET_REASON);
    switch
        .or(target)
        .or_else(|| entry_reason(pair, key))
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

fn manifest_depth(manifest: &str) -> usize {
    let parts = manifest.split(['/', '\\']).filter(|part| !part.is_empty() && *part != ".");
    parts.count().saturating_sub(1)
}

fn step(depth: usize, part: &str) -> Option<usize> {
    match part {
        "" | "." => Some(depth),
        ".." => depth.checked_sub(1),
        _ => Some(depth.saturating_add(1)),
    }
}

fn escapes_repo(manifest: &str, dependency: &str) -> bool {
    let climbs = dependency.split(['/', '\\']).try_fold(manifest_depth(manifest), step).is_none();
    dependency.starts_with(['/', '\\']) || climbs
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
        "lib.crate-type" => has_proc_macro_type(after) && !has_proc_macro_type(before),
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

#[cfg(test)]
mod tests {
    use super::review;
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
    fn deleted_manifest_is_left_to_the_test_vanish_rule() {
        assert_eq!(run("crates/a/Cargo.toml", Some(BASE), None), Vec::new());
    }
}
