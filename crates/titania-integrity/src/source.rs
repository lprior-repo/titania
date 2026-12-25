use proc_macro2::Span;
use quote::ToTokens;
use syn::{
    Attribute, File, ItemFn, ItemMod, Meta, MetaList, Token, punctuated::Punctuated,
    spanned::Spanned as _, visit::Visit,
};

const TEST_ATTRIBUTES: &[&str] = &["test", "rstest", "test_case", "quickcheck", "proptest"];
const TEST_DIRECTORIES: &[&str] = &["tests", "benches", "fuzz", "verification"];

#[derive(Debug, Clone)]
pub struct TestFn {
    pub module: String,
    pub item: ItemFn,
}

#[must_use]
pub fn is_rust(path: &str) -> bool {
    std::path::Path::new(path).extension().is_some_and(|extension| extension == "rs")
}

#[must_use]
pub fn is_test_path(path: &str) -> bool {
    !path.split('/').any(|part| part == "src")
        && path.split('/').any(|part| TEST_DIRECTORIES.contains(&part))
}

#[must_use]
pub fn is_fixture(path: &str) -> bool {
    is_test_path(path) && path.split('/').any(|part| part == "fixtures")
}

#[must_use]
pub fn parse(source: &str) -> Option<File> {
    let Ok(file) = syn::parse_file(source) else {
        return None;
    };
    Some(file)
}

#[must_use]
pub fn line_of(span: Span) -> u32 {
    u32::try_from(span.start().line).map_or(0, |line| line)
}

#[must_use]
pub fn line_of_node(node: &impl ToTokens) -> u32 {
    line_of(node.span())
}

#[must_use]
pub fn tokens(node: &impl ToTokens) -> String {
    node.to_token_stream().to_string()
}

#[must_use]
pub fn is_test_attribute(attribute: &Attribute) -> bool {
    attribute
        .path()
        .segments
        .last()
        .is_some_and(|segment| TEST_ATTRIBUTES.iter().any(|name| segment.ident == name))
}

#[must_use]
pub fn is_test_module(attributes: &[Attribute]) -> bool {
    attributes.iter().filter(|attribute| attribute.path().is_ident("cfg")).any(|attribute| {
        attribute.parse_args::<Meta>().is_ok_and(|predicate| requires_test(&predicate))
    })
}

fn requires_test(predicate: &Meta) -> bool {
    let mut pending = vec![predicate.clone()];
    let mut found = false;
    while let Some(next) = pending.pop() {
        found |= next.path().is_ident("test") && matches!(next, Meta::Path(_));
        pending.extend(members_of_all(&next));
    }
    found
}

fn members_of_all(predicate: &Meta) -> Vec<Meta> {
    match predicate {
        Meta::List(list) if list.path.is_ident("all") => members(list),
        _ => Vec::new(),
    }
}

fn members(list: &MetaList) -> Vec<Meta> {
    list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
        .map_or_else(|_| Vec::new(), |parsed| parsed.into_iter().collect())
}

struct TestFinder {
    module: Vec<String>,
    found: Vec<TestFn>,
}

impl<'ast> Visit<'ast> for TestFinder {
    fn visit_item_mod(&mut self, module: &'ast ItemMod) {
        self.module.push(format!("{}::", module.ident));
        syn::visit::visit_item_mod(self, module);
        drop(self.module.pop());
    }

    fn visit_item_fn(&mut self, function: &'ast ItemFn) {
        let is_test = function.attrs.iter().any(is_test_attribute);
        let test = TestFn { module: self.module.concat(), item: function.clone() };
        self.found.extend(is_test.then_some(test));
        syn::visit::visit_item_fn(self, function);
    }
}

#[must_use]
pub fn test_functions(file: &File) -> Vec<TestFn> {
    let mut finder = TestFinder { module: Vec::new(), found: Vec::new() };
    finder.visit_file(file);
    finder.found
}

#[cfg(test)]
mod tests {
    use super::{is_fixture, is_test_module, is_test_path, line_of_node, parse, test_functions};

    #[test]
    fn finds_tests_in_nested_modules_in_source_order() {
        let file = parse(
            "#[cfg(test)]\nmod tests {\n    #[test]\n    fn one() {}\n    fn helper() {}\n}\n#[tokio::test]\nasync fn two() {}\n",
        )
        .expect("valid source");
        let found = test_functions(&file)
            .iter()
            .map(|test| {
                format!("{}{}@{}", test.module, test.item.sig.ident, line_of_node(&test.item))
            })
            .collect::<Vec<_>>();
        assert_eq!(found, ["tests::one@3", "two@7"]);
        let syn::Item::Mod(module) = &file.items[0] else { panic!("module expected") };
        assert!(is_test_module(&module.attrs));
    }

    #[test]
    fn a_module_is_test_code_only_when_it_needs_test() {
        let verdict = |predicate: &str| {
            let file = parse(&format!("#[cfg({predicate})]\nmod m {{}}\n")).expect("valid source");
            let syn::Item::Mod(module) = &file.items[0] else { panic!("module expected") };
            is_test_module(&module.attrs)
        };
        assert!(verdict("test"));
        assert!(verdict("all(test, unix)"));
        assert!(verdict("all(unix, all(not(miri), test))"));
        assert!(!verdict("any(test, unix)"));
        assert!(!verdict("not(test)"));
        assert!(!verdict("all(any(test, unix), unix)"));
        assert!(!verdict("foo::test"));
    }

    #[test]
    fn a_folder_called_tests_inside_src_is_production_code() {
        assert!(is_test_path("crates/a/tests/api.rs"));
        assert!(!is_test_path("crates/a/src/tests/api.rs"));
        assert!(!is_test_path("src/lib.rs"));
        assert!(is_fixture("crates/a/tests/fixtures/bad.rs"));
        assert!(!is_fixture("crates/a/src/tests/fixtures/bad.rs"));
    }
}
