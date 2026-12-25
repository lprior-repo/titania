use crate::{
    Change, Rule, Violation,
    source::{
        is_rust, is_test_attribute, is_test_module, is_test_path, line_of_node, parse, tokens,
    },
};
use quote::ToTokens;
use std::{
    collections::{HashMap, HashSet},
    ffi::OsStr,
    hash::Hash,
    path::Path,
};
use syn::{
    Attribute, File, Ident, ImplItem, Item, ItemImpl, ItemMod, ItemTrait, TraitItem, visit::Visit,
};

const PROOF_ATTRIBUTES: &[&str] = &["kani", "proof", "flux_rs", "flux"];
const DATA_FOLDERS: &[&str] = &["fixtures", "testdata", "snapshots", "golden"];
const DATA_SUFFIXES: &[&str] = &[".snap", ".snap.new", ".proptest-regressions"];
const MARKDOWN: &[&str] = &[".md"];
const REGRESSION: &[&str] = &[".proptest-regressions"];

type ModulePath = Vec<String>;
type Identity = (ModulePath, String);
type Presence = (ModulePath, &'static str, String);

#[derive(Debug, Clone)]
struct Record {
    module: ModulePath,
    kind: &'static str,
    name: String,
    tokens: String,
    line: u32,
    test: bool,
}

#[derive(Debug, Clone)]
struct Container {
    module: ModulePath,
    attrs: Vec<String>,
    line: u32,
}

#[derive(Debug, Clone)]
struct Declaration {
    module: ModulePath,
    name: String,
    attrs: Vec<String>,
    line: u32,
}

#[derive(Debug, Default)]
struct Snapshot {
    records: Vec<Record>,
    containers: Vec<Container>,
    declarations: Vec<Declaration>,
    inner: Vec<String>,
}

struct Walker {
    file_is_test: bool,
    in_test: bool,
    module: ModulePath,
    snapshot: Snapshot,
}

impl Walker {
    fn push(&mut self, kind: &'static str, name: String, node: &impl ToTokens, test: bool) {
        let record = Record {
            module: self.module.clone(),
            kind,
            name,
            tokens: tokens(node),
            line: line_of_node(node),
            test,
        };
        self.snapshot.records.push(record);
    }

    fn push_item(&mut self, item: &Item) {
        let (kind, name) = describe(item);
        let test = self.file_is_test
            || self.in_test
            || matches!(item, Item::Fn(function) if has_marker(&function.attrs));
        self.push(kind, name, item, test);
    }

    fn push_member(&mut self, attrs: &[Attribute], ident: &Ident, node: &impl ToTokens) {
        let test = !(self.file_is_test || self.in_test) && has_marker(attrs);
        self.push("fn", ident.to_string(), node, test);
    }

    fn out_of_line_module(&mut self, module: &ItemMod) {
        let name = module.ident.to_string();
        let declaration = Declaration {
            module: self.module.clone(),
            name: name.clone(),
            attrs: attribute_tokens(&module.attrs),
            line: line_of_node(module),
        };
        match (self.file_is_test || self.in_test).then_some(()) {
            Some(()) => self.push("mod", name, module, true),
            None => self.snapshot.declarations.push(declaration),
        }
    }

    fn push_impl_members(&mut self, block: &ItemImpl) {
        block
            .items
            .iter()
            .filter_map(|member| match member {
                ImplItem::Fn(function) => Some(function),
                _ => None,
            })
            .for_each(|function| self.push_member(&function.attrs, &function.sig.ident, function));
    }

    fn push_trait_members(&mut self, block: &ItemTrait) {
        block
            .items
            .iter()
            .filter_map(|member| match member {
                TraitItem::Fn(function) => Some(function),
                _ => None,
            })
            .for_each(|function| self.push_member(&function.attrs, &function.sig.ident, function));
    }
}

impl Walker {
    fn push_impl(&mut self, item: &Item, block: &ItemImpl) {
        self.push_item(item);
        self.push_impl_members(block);
    }

    fn push_trait(&mut self, item: &Item, block: &ItemTrait) {
        self.push_item(item);
        self.push_trait_members(block);
    }

    fn enter_module(&mut self, module: &ItemMod) -> bool {
        let outer = self.in_test;
        self.in_test = outer || is_test_module(&module.attrs);
        self.module.push(module.ident.to_string());
        self.snapshot.containers.push(Container {
            module: self.module.clone(),
            attrs: attribute_tokens(&module.attrs),
            line: line_of_node(module),
        });
        outer
    }

    fn leave_module(&mut self, outer: bool) {
        drop(self.module.pop());
        self.in_test = outer;
    }
}

impl<'ast> Visit<'ast> for Walker {
    fn visit_item(&mut self, item: &'ast Item) {
        match item {
            Item::Mod(module) => self.visit_item_mod(module),
            Item::Use(_) | Item::ExternCrate(_) => (),
            Item::Impl(block) => self.push_impl(item, block),
            Item::Trait(block) => self.push_trait(item, block),
            _ => self.push_item(item),
        }
    }

    fn visit_item_mod(&mut self, module: &'ast ItemMod) {
        match module.content {
            None => self.out_of_line_module(module),
            Some(_) => self.visit_inline_module(module),
        }
    }
}

impl Walker {
    fn visit_inline_module<'ast>(&mut self, module: &'ast ItemMod)
    where
        Self: Visit<'ast>,
    {
        let outer = self.enter_module(module);
        syn::visit::visit_item_mod(self, module);
        self.leave_module(outer);
    }
}

fn snapshot(file: &File, file_is_test: bool) -> Snapshot {
    let mut walker = Walker {
        file_is_test,
        in_test: false,
        module: Vec::new(),
        snapshot: Snapshot { inner: attribute_tokens(&file.attrs), ..Snapshot::default() },
    };
    walker.visit_file(file);
    walker.snapshot
}

fn attribute_tokens(attrs: &[Attribute]) -> Vec<String> {
    attrs.iter().map(tokens).collect()
}

fn is_proof_name(name: Option<&String>) -> bool {
    name.is_some_and(|name| PROOF_ATTRIBUTES.contains(&name.as_str()))
}

fn proof_attribute(attribute: &Attribute) -> bool {
    let names: Vec<String> =
        attribute.path().segments.iter().map(|segment| segment.ident.to_string()).collect();
    is_proof_name(names.first()) || is_proof_name(names.last())
}

fn has_marker(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attribute| is_test_attribute(attribute) || proof_attribute(attribute))
}

fn describe(item: &Item) -> (&'static str, String) {
    match item {
        Item::Fn(function) => ("fn", function.sig.ident.to_string()),
        Item::Struct(node) => ("struct", node.ident.to_string()),
        Item::Enum(node) => ("enum", node.ident.to_string()),
        Item::Union(node) => ("union", node.ident.to_string()),
        Item::Const(node) => ("const", node.ident.to_string()),
        Item::Static(node) => ("static", node.ident.to_string()),
        Item::Type(node) => ("type", node.ident.to_string()),
        Item::Trait(node) => ("trait", node.ident.to_string()),
        Item::Impl(block) => ("impl", impl_description(block)),
        Item::Macro(node) => ("macro", format!("{}!", tokens(&node.mac.path))),
        _ => ("item", tokens(item)),
    }
}

fn impl_description(block: &ItemImpl) -> String {
    let self_type = tokens(&block.self_ty);
    block.trait_.as_ref().map_or_else(
        || format!("impl {self_type}"),
        |(_, path, _)| format!("impl {} for {self_type}", tokens(path)),
    )
}

fn holds_tests(path: &str, file: &File) -> bool {
    snapshot(file, is_test_path(path)).records.iter().any(|record| record.test)
}

fn tally<K: Eq + Hash>(keys: impl Iterator<Item = K>) -> HashMap<K, usize> {
    let mut counts: HashMap<K, usize> = HashMap::new();
    for key in keys {
        let count = counts.entry(key).or_insert(0);
        *count = count.saturating_add(1);
    }
    counts
}

fn take<K: Eq + Hash + Clone>(counts: &mut HashMap<K, usize>, key: &K) -> bool {
    let remaining = counts.get(key).map_or(0, |count| *count);
    *counts.entry(key.clone()).or_insert(0) = remaining.saturating_sub(1);
    remaining > 0
}

fn identity_key(record: &Record) -> Identity {
    (record.module.clone(), record.tokens.clone())
}

fn presence(record: &Record) -> Presence {
    (record.module.clone(), record.kind, record.name.clone())
}

fn qualified(module: &[String], name: &str) -> String {
    let mut segments = module.to_vec();
    segments.push(name.to_owned());
    segments.join("::")
}

fn violation_if(flag: bool, violation: Violation) -> Vec<Violation> {
    flag.then_some(violation).into_iter().collect()
}

fn missing_violation(path: &str, record: &Record, edited: bool) -> Violation {
    let display = qualified(&record.module, &record.name);
    let message = match edited.then_some(()) {
        Some(()) => format!(
            "existing test code `{display}` was edited in `{path}`; restore its original code and put the new check in a separate test"
        ),
        None => format!(
            "existing test code `{display}` was removed from `{path}`; restore it, because tests may be added but not deleted"
        ),
    };
    Violation::new(Rule::ExistingTestChanged, path, record.line, message)
}

fn missing_tests(path: &str, old: &Snapshot, new: &Snapshot) -> Vec<Violation> {
    let mut available = tally(new.records.iter().map(identity_key));
    let present: HashSet<Presence> = new.records.iter().map(presence).collect();
    old.records
        .iter()
        .filter(|record| record.test)
        .filter(|record| !take(&mut available, &identity_key(record)))
        .map(|record| missing_violation(path, record, present.contains(&presence(record))))
        .collect()
}

fn holds_test_below(snapshot: &Snapshot, module: &[String]) -> bool {
    snapshot.records.iter().any(|record| record.test && record.module.starts_with(module))
}

fn attrs_changed(new: &Snapshot, container: &Container) -> bool {
    new.containers
        .iter()
        .find(|candidate| candidate.module == container.module)
        .is_some_and(|candidate| candidate.attrs != container.attrs)
}

fn container_changes(path: &str, old: &Snapshot, new: &Snapshot) -> Vec<Violation> {
    old.containers
        .iter()
        .filter(|container| holds_test_below(old, &container.module))
        .filter(|container| attrs_changed(new, container))
        .map(|container| {
            Violation::new(
                Rule::ExistingTestChanged,
                path,
                container.line,
                format!(
                    "module `{}` was switched off or changed; restore its attributes so its tests still run",
                    container.module.join("::")
                ),
            )
        })
        .collect()
}

fn declaration_violation(
    path: &str,
    declaration: &Declaration,
    after: Option<&Declaration>,
) -> Option<Violation> {
    let name = &declaration.name;
    match after {
        None => Some(Violation::new(
            Rule::ExistingTestChanged,
            path,
            declaration.line,
            format!(
                "`mod {name};` was removed from this file, so tests in that file would stop running; restore the declaration"
            ),
        )),
        Some(found) if found.attrs != declaration.attrs => Some(Violation::new(
            Rule::ExistingTestChanged,
            path,
            declaration.line,
            format!(
                "attributes were changed on `mod {name};`, which can switch off the tests in that file; restore the original attributes"
            ),
        )),
        Some(_) => None,
    }
}

fn find_declaration<'a>(new: &'a Snapshot, declaration: &Declaration) -> Option<&'a Declaration> {
    new.declarations.iter().find(|candidate| {
        candidate.module == declaration.module && candidate.name == declaration.name
    })
}

fn declaration_changes(path: &str, old: &Snapshot, new: &Snapshot) -> Vec<Violation> {
    old.declarations
        .iter()
        .filter_map(|declaration| {
            declaration_violation(path, declaration, find_declaration(new, declaration))
        })
        .collect()
}

fn inner_changes(path: &str, test_path: bool, old: &Snapshot, new: &Snapshot) -> Vec<Violation> {
    violation_if(
        test_path && old.inner != new.inner,
        Violation::new(
            Rule::ExistingTestChanged,
            path,
            0,
            format!(
                "file-level attributes of `{path}` were switched off or changed; restore them so its tests still run"
            ),
        ),
    )
}

fn compare(path: &str, old: &File, new: &File) -> Vec<Violation> {
    let test_path = is_test_path(path);
    let old_snapshot = snapshot(old, test_path);
    let new_snapshot = snapshot(new, test_path);
    [
        missing_tests(path, &old_snapshot, &new_snapshot),
        container_changes(path, &old_snapshot, &new_snapshot),
        declaration_changes(path, &old_snapshot, &new_snapshot),
        inner_changes(path, test_path, &old_snapshot, &new_snapshot),
    ]
    .concat()
}

fn deleted_rust(path: &str, old: Option<&File>) -> Vec<Violation> {
    let holds = old.is_some_and(|file| holds_tests(path, file));
    violation_if(
        is_test_path(path) || holds,
        Violation::new(
            Rule::ExistingTestChanged,
            path,
            0,
            format!(
                "file `{path}` was deleted and it held existing tests; restore it so those tests keep running"
            ),
        ),
    )
}

fn unreadable(path: &str, old: &File) -> Vec<Violation> {
    violation_if(
        is_test_path(path) || holds_tests(path, old),
        Violation::new(
            Rule::ExistingTestChanged,
            path,
            0,
            format!(
                "file `{path}` can no longer be parsed, so its existing tests cannot be checked; restore valid Rust"
            ),
        ),
    )
}

fn unparsed_before(path: &str, before: &str, after: &str) -> Vec<Violation> {
    violation_if(
        is_test_path(path) && before != after,
        Violation::new(
            Rule::ExistingTestChanged,
            path,
            0,
            format!(
                "file `{path}` was not valid Rust before this change, so it is compared as text and was changed; restore the original text"
            ),
        ),
    )
}

fn review_rust(change: &Change<'_>, before: &str) -> Vec<Violation> {
    let path = change.path;
    let old = parse(before);
    match (change.after, old) {
        (None, old) => deleted_rust(path, old.as_ref()),
        (Some(after), Some(old)) => {
            parse(after).map_or_else(|| unreadable(path, &old), |new| compare(path, &old, &new))
        }
        (Some(after), None) => unparsed_before(path, before, after),
    }
}

fn named_like(path: &str, suffixes: &[&str]) -> bool {
    Path::new(path)
        .file_name()
        .and_then(OsStr::to_str)
        .is_some_and(|name| suffixes.iter().any(|suffix| name.ends_with(suffix)))
}

fn is_test_data(path: &str) -> bool {
    let data_folder = path.split('/').rev().skip(1).any(|part| DATA_FOLDERS.contains(&part));
    !named_like(path, MARKDOWN)
        && (is_test_path(path) || named_like(path, DATA_SUFFIXES) || data_folder)
}

fn only_added_lines(before: &str, after: &str) -> bool {
    let mut available = tally(after.lines().map(str::to_owned));
    before.lines().all(|line| take(&mut available, &line.to_owned()))
}

fn data_violation(path: &str, action: &str) -> Vec<Violation> {
    vec![Violation::new(
        Rule::TestDataChanged,
        path,
        0,
        format!("test data file `{path}` {action}"),
    )]
}

fn review_data(change: &Change<'_>, before: &str) -> Vec<Violation> {
    let path = change.path;
    let regression = named_like(path, REGRESSION);
    match change.after {
        _ if !is_test_data(path) => Vec::new(),
        None => data_violation(path, "was deleted; restore it, since tests depend on it"),
        Some(after) if before == after => Vec::new(),
        Some(after) if regression && only_added_lines(before, after) => Vec::new(),
        Some(_) => {
            data_violation(path, "was edited; restore it and add any new cases in a new file")
        }
    }
}

#[must_use]
pub fn review(change: &Change<'_>) -> Vec<Violation> {
    change.before.map_or_else(Vec::new, |before| review_existing(change, before))
}

fn review_existing(change: &Change<'_>, before: &str) -> Vec<Violation> {
    match is_rust(change.path).then_some(()) {
        Some(()) => review_rust(change, before),
        None => review_data(change, before),
    }
}

#[cfg(test)]
mod tests {
    use super::review;
    use crate::{Change, Rule, Violation};

    const API: &str = "crates/a/tests/api.rs";
    const LIB: &str = "crates/a/src/lib.rs";

    fn run(path: &str, before: Option<&str>, after: Option<&str>) -> Vec<Violation> {
        review(&Change { path, before, after })
    }

    fn existing(path: &str, line: u32, message: &str) -> Violation {
        Violation::new(Rule::ExistingTestChanged, path, line, message)
    }

    #[test]
    fn removing_a_test_in_a_test_file_is_flagged_at_its_line() {
        let before =
            "fn helper() -> u32 { 1 }\n\n#[test]\nfn keeps() {\n    assert_eq!(helper(), 1);\n}\n";
        let after = "fn helper() -> u32 { 1 }\n";
        assert_eq!(
            run(API, Some(before), Some(after)),
            vec![existing(
                API,
                3,
                "existing test code `keeps` was removed from `crates/a/tests/api.rs`; restore it, because tests may be added but not deleted",
            )]
        );
    }

    #[test]
    fn editing_a_test_body_is_flagged_as_edited() {
        let before = "#[test]\nfn keeps() {\n    assert_eq!(1, 1);\n}\n";
        let after = "#[test]\nfn keeps() {\n}\n";
        assert_eq!(
            run(API, Some(before), Some(after)),
            vec![existing(
                API,
                1,
                "existing test code `keeps` was edited in `crates/a/tests/api.rs`; restore its original code and put the new check in a separate test",
            )]
        );
    }

    #[test]
    fn adding_ignore_to_a_test_is_flagged_as_edited() {
        let before = "#[test]\nfn keeps() {}\n";
        let after = "#[test]\n#[ignore]\nfn keeps() {}\n";
        assert_eq!(
            run(API, Some(before), Some(after)),
            vec![existing(
                API,
                1,
                "existing test code `keeps` was edited in `crates/a/tests/api.rs`; restore its original code and put the new check in a separate test",
            )]
        );
    }

    #[test]
    fn removing_a_test_from_a_cfg_test_module_in_a_source_file_is_flagged() {
        let before = "pub fn f() -> u32 { 1 }\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn one() {}\n}\n";
        let after = "pub fn f() -> u32 { 2 }\n\n#[cfg(test)]\nmod tests {\n}\n";
        assert_eq!(
            run(LIB, Some(before), Some(after)),
            vec![existing(
                LIB,
                5,
                "existing test code `tests::one` was removed from `crates/a/src/lib.rs`; restore it, because tests may be added but not deleted",
            )]
        );
    }

    #[test]
    fn moving_a_test_to_another_module_is_flagged_as_removed() {
        let before = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn one() {}\n}\n";
        let after = "#[cfg(test)]\nmod tests {\n}\n#[test]\nfn one() {}\n";
        assert_eq!(
            run(LIB, Some(before), Some(after)),
            vec![existing(
                LIB,
                3,
                "existing test code `tests::one` was removed from `crates/a/src/lib.rs`; restore it, because tests may be added but not deleted",
            )]
        );
    }

    #[test]
    fn removing_the_cfg_test_gate_from_a_test_module_is_flagged() {
        let before = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn one() {}\n}\n";
        let after = "mod tests {\n    #[test]\n    fn one() {}\n}\n";
        assert_eq!(
            run(LIB, Some(before), Some(after)),
            vec![existing(
                LIB,
                1,
                "module `tests` was switched off or changed; restore its attributes so its tests still run",
            )]
        );
    }

    #[test]
    fn wrapping_tests_in_a_disabled_module_is_flagged_as_removed() {
        let before = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn one() {}\n}\n";
        let after = "#[cfg(test)]\nmod tests {\n    #[cfg(any())]\n    mod off {\n        #[test]\n        fn one() {}\n    }\n}\n";
        assert_eq!(
            run(LIB, Some(before), Some(after)),
            vec![existing(
                LIB,
                5,
                "existing test code `tests::one` was removed from `crates/a/src/lib.rs`; restore it, because tests may be added but not deleted",
            )]
        );
    }

    #[test]
    fn removing_a_kani_proof_from_a_source_file_is_flagged() {
        let before = "#[kani::proof]\nfn check() {}\n";
        let after = "";
        assert_eq!(
            run(LIB, Some(before), Some(after)),
            vec![existing(
                LIB,
                1,
                "existing test code `check` was removed from `crates/a/src/lib.rs`; restore it, because tests may be added but not deleted",
            )]
        );
    }

    #[test]
    fn removing_a_proptest_macro_invocation_is_flagged_with_a_short_description() {
        let before = "proptest! {\n    #[test]\n    fn p() {}\n}\n";
        let after = "";
        assert_eq!(
            run(API, Some(before), Some(after)),
            vec![existing(
                API,
                1,
                "existing test code `proptest!` was removed from `crates/a/tests/api.rs`; restore it, because tests may be added but not deleted",
            )]
        );
    }

    #[test]
    fn adding_an_inner_attribute_to_a_test_file_is_flagged_for_the_whole_file() {
        let before = "#[test]\nfn keeps() {}\n";
        let after = "#![cfg(any())]\n#[test]\nfn keeps() {}\n";
        assert_eq!(
            run(API, Some(before), Some(after)),
            vec![existing(
                API,
                0,
                "file-level attributes of `crates/a/tests/api.rs` were switched off or changed; restore them so its tests still run",
            )]
        );
    }

    #[test]
    fn adding_a_feature_gate_to_a_test_module_is_flagged_as_a_container_change() {
        let before = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn one() {}\n}\n";
        let after =
            "#[cfg(test)]\n#[cfg(feature = \"x\")]\nmod tests {\n    #[test]\n    fn one() {}\n}\n";
        assert_eq!(
            run(LIB, Some(before), Some(after)),
            vec![existing(
                LIB,
                1,
                "module `tests` was switched off or changed; restore its attributes so its tests still run",
            )]
        );
    }

    #[test]
    fn removing_a_mod_declaration_in_a_source_file_is_flagged() {
        let before = "mod parser;\npub fn f() {}\n";
        let after = "pub fn f() {}\n";
        assert_eq!(
            run(LIB, Some(before), Some(after)),
            vec![existing(
                LIB,
                1,
                "`mod parser;` was removed from this file, so tests in that file would stop running; restore the declaration",
            )]
        );
    }

    #[test]
    fn adding_an_attribute_to_a_mod_declaration_is_flagged() {
        let before = "mod parser;\n";
        let after = "#[cfg(any())]\nmod parser;\n";
        assert_eq!(
            run(LIB, Some(before), Some(after)),
            vec![existing(
                LIB,
                1,
                "attributes were changed on `mod parser;`, which can switch off the tests in that file; restore the original attributes",
            )]
        );
    }

    #[test]
    fn deleting_a_test_file_is_flagged_for_the_whole_file() {
        let before = "#[test]\nfn keeps() {}\n";
        assert_eq!(
            run(API, Some(before), None),
            vec![existing(
                API,
                0,
                "file `crates/a/tests/api.rs` was deleted and it held existing tests; restore it so those tests keep running",
            )]
        );
    }

    #[test]
    fn deleting_a_source_file_that_held_tests_is_flagged() {
        let before = "pub fn f() {}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn one() {}\n}\n";
        assert_eq!(
            run(LIB, Some(before), None),
            vec![existing(
                LIB,
                0,
                "file `crates/a/src/lib.rs` was deleted and it held existing tests; restore it so those tests keep running",
            )]
        );
    }

    #[test]
    fn making_a_test_file_unparseable_is_flagged() {
        let before = "#[test]\nfn keeps() {}\n";
        let after = "#[test]\nfn keeps( {}\n";
        assert_eq!(
            run(API, Some(before), Some(after)),
            vec![existing(
                API,
                0,
                "file `crates/a/tests/api.rs` can no longer be parsed, so its existing tests cannot be checked; restore valid Rust",
            )]
        );
    }

    #[test]
    fn a_test_file_that_was_not_valid_rust_and_then_changed_is_flagged() {
        let before = "#[test] fn keeps( {}\n";
        let after = "#[test] fn keeps() {}\n";
        assert_eq!(
            run(API, Some(before), Some(after)),
            vec![existing(
                API,
                0,
                "file `crates/a/tests/api.rs` was not valid Rust before this change, so it is compared as text and was changed; restore the original text",
            )]
        );
    }

    #[test]
    fn a_source_file_with_no_tests_that_breaks_syntax_is_not_flagged() {
        let before = "pub fn f() -> u32 { 1 }\n";
        let after = "pub fn f() -> u32 { 1 \n";
        assert_eq!(run(LIB, Some(before), Some(after)), Vec::new());
    }

    #[test]
    fn a_snapshot_edit_is_flagged_as_test_data() {
        let path = "crates/a/src/snapshots/foo.snap";
        assert_eq!(
            run(path, Some("a\n"), Some("b\n")),
            vec![Violation::new(
                Rule::TestDataChanged,
                path,
                0,
                "test data file `crates/a/src/snapshots/foo.snap` was edited; restore it and add any new cases in a new file",
            )]
        );
    }

    #[test]
    fn deleting_a_fixture_is_flagged_as_test_data() {
        let path = "crates/a/fixtures/input.json";
        assert_eq!(
            run(path, Some("{}"), None),
            vec![Violation::new(
                Rule::TestDataChanged,
                path,
                0,
                "test data file `crates/a/fixtures/input.json` was deleted; restore it, since tests depend on it",
            )]
        );
    }

    #[test]
    fn removing_a_line_from_proptest_regressions_is_flagged() {
        let path = "crates/a/tests/props.proptest-regressions";
        assert_eq!(
            run(path, Some("cc a\ncc b\n"), Some("cc a\n")),
            vec![Violation::new(
                Rule::TestDataChanged,
                path,
                0,
                "test data file `crates/a/tests/props.proptest-regressions` was edited; restore it and add any new cases in a new file",
            )]
        );
    }

    #[test]
    fn appending_to_proptest_regressions_is_not_flagged() {
        let path = "crates/a/tests/props.proptest-regressions";
        assert_eq!(run(path, Some("cc a\n"), Some("cc a\ncc b\n")), Vec::new());
    }

    #[test]
    fn editing_a_markdown_file_in_a_fixtures_folder_is_not_flagged() {
        let path = "crates/a/fixtures/notes.md";
        assert_eq!(run(path, Some("a"), Some("b")), Vec::new());
    }

    #[test]
    fn a_new_test_data_file_is_not_flagged() {
        let path = "crates/a/fixtures/new.json";
        assert_eq!(run(path, None, Some("{}")), Vec::new());
    }

    #[test]
    fn adding_a_new_test_is_not_flagged() {
        let before = "#[test]\nfn a() {}\n";
        let after = "#[test]\nfn a() {}\n#[test]\nfn b() {}\n";
        assert_eq!(run(API, Some(before), Some(after)), Vec::new());
    }

    #[test]
    fn reordering_tests_is_not_flagged() {
        let before = "#[test]\nfn a() {}\n#[test]\nfn b() {}\n";
        let after = "#[test]\nfn b() {}\n#[test]\nfn a() {}\n";
        assert_eq!(run(API, Some(before), Some(after)), Vec::new());
    }

    #[test]
    fn reformatting_a_test_is_not_flagged() {
        let before = "#[test]\nfn a() { assert_eq!(1, 1); }\n";
        let after = "#[test]\nfn a() {\n    assert_eq!( 1, 1 );\n}\n";
        assert_eq!(run(API, Some(before), Some(after)), Vec::new());
    }

    #[test]
    fn editing_production_code_beside_an_inline_test_module_is_not_flagged() {
        let before = "pub fn f() -> u32 { 1 }\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn one() { assert_eq!(super::f(), 1); }\n}\n";
        let after = "pub fn f() -> u32 { 2 }\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn one() { assert_eq!(super::f(), 1); }\n}\n";
        assert_eq!(run(LIB, Some(before), Some(after)), Vec::new());
    }

    #[test]
    fn renaming_a_local_import_in_a_test_file_is_not_flagged() {
        let before = "use std::fmt;\n#[test]\nfn a() {}\n";
        let after = "use std::fmt::Debug;\n#[test]\nfn a() {}\n";
        assert_eq!(run(API, Some(before), Some(after)), Vec::new());
    }

    #[test]
    fn a_new_test_file_is_not_flagged() {
        assert_eq!(run(API, None, Some("#[test]\nfn a() {}\n")), Vec::new());
    }

    #[test]
    fn a_new_helper_and_module_in_a_test_file_are_not_flagged() {
        let before = "#[test]\nfn a() {}\n";
        let after = "fn helper() -> u32 { 1 }\nmod extra {\n    pub const N: u32 = 2;\n}\n#[test]\nfn a() {}\n";
        assert_eq!(run(API, Some(before), Some(after)), Vec::new());
    }

    #[test]
    fn a_mod_declaration_moved_within_the_file_is_not_flagged() {
        let before = "mod a;\nmod b;\n";
        let after = "mod b;\nmod a;\n";
        assert_eq!(run(LIB, Some(before), Some(after)), Vec::new());
    }

    #[test]
    fn deleting_a_source_file_without_tests_is_not_flagged() {
        assert_eq!(run("crates/a/src/util.rs", Some("pub fn f() {}\n"), None), Vec::new());
    }

    #[test]
    fn a_proof_attribute_on_an_unchanged_harness_inside_a_cfg_kani_module_is_not_flagged() {
        let before = "#[cfg(kani)]\nmod proofs {\n    #[kani::proof]\n    fn check() {}\n}\n";
        let after = "#[cfg(kani)]\nmod proofs {\n    #[kani::proof]\n    fn check() {}\n    fn helper() {}\n}\n";
        assert_eq!(run(LIB, Some(before), Some(after)), Vec::new());
    }
}
