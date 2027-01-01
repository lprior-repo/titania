use ast_grep_core::{AstGrep, Node, tree_sitter::StrDoc};
use ast_grep_language::Rust;

type RustNode<'r> = Node<'r, StrDoc<Rust>>;

const QUALIFIED_BUILDER: &str = "turmoil::Builder::new";
const BARE_BUILDER: &str = "Builder::new";
const LOCAL_PATH_PREFIXES: &[&str] = &["super::", "self::", "crate::"];
const TURMOIL_IMPORT: &str = "turmoil::";
const BUILDER_SEGMENT: &str = "Builder";
const TEST_ATTRIBUTE: &str = "#[test]";
const TOKIO_TEST_ATTRIBUTE: &str = "#[tokio::test";
const START_PAUSED: &str = "start_paused=true";
const PAUSE_CALL_SUFFIX: &str = "time::pause";
const IGNORE_ATTRIBUTE: &str = "#[ignore";
const RUN_CALL_SUFFIX: &str = ".run()";

#[must_use]
pub(super) fn source_runs_turmoil_sim(source: &str) -> bool {
    let grep = AstGrep::new(source, Rust);
    let root = grep.root();
    builds_turmoil_sim(&root) && root.dfs().any(|node| is_live_test_running_sim(&node))
}

fn builds_turmoil_sim(root: &RustNode<'_>) -> bool {
    let imports_builder = root.dfs().any(|node| imports_turmoil_builder(&node));
    root.dfs()
        .filter(|node| node.kind() == "call_expression")
        .filter_map(|call| call.field("function"))
        .any(|function| names_turmoil_builder(&compact(&function.text()), imports_builder))
}

fn names_turmoil_builder(path: &str, imports_builder: bool) -> bool {
    path == QUALIFIED_BUILDER || (imports_builder && strip_local_prefixes(path) == BARE_BUILDER)
}

fn strip_local_prefixes(path: &str) -> &str {
    let mut rest = path;
    while let Some(stripped) =
        LOCAL_PATH_PREFIXES.iter().find_map(|prefix| rest.strip_prefix(prefix))
    {
        rest = stripped;
    }
    rest
}

fn imports_turmoil_builder(node: &RustNode<'_>) -> bool {
    if node.kind() != "use_declaration" {
        return false;
    }
    let text = compact(&node.text());
    let tree = text.trim_start_matches("pub").trim_start_matches("use").trim_start_matches(':');
    tree.starts_with(TURMOIL_IMPORT)
        && tree
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(|part| part == BUILDER_SEGMENT)
}

#[must_use]
pub(super) fn source_runs_paused_clock_test(source: &str) -> bool {
    let grep = AstGrep::new(source, Rust);
    grep.root().dfs().any(|node| is_live_paused_clock_test(&node))
}

fn is_live_test_running_sim(node: &RustNode<'_>) -> bool {
    let attributes = function_attributes(node);
    attributes.iter().any(|attribute| attribute == TEST_ATTRIBUTE)
        && is_live(&attributes)
        && node.dfs().any(|inner| is_run_call(&inner))
}

fn is_live_paused_clock_test(node: &RustNode<'_>) -> bool {
    let attributes = function_attributes(node);
    let is_test = attributes.iter().any(|attribute| {
        attribute == TEST_ATTRIBUTE || attribute.starts_with(TOKIO_TEST_ATTRIBUTE)
    });
    let paused_by_attribute = attributes.iter().any(|attribute| {
        attribute.starts_with(TOKIO_TEST_ATTRIBUTE) && attribute.contains(START_PAUSED)
    });
    is_test
        && is_live(&attributes)
        && (paused_by_attribute || node.dfs().any(|inner| is_pause_call(&inner)))
}

fn function_attributes(node: &RustNode<'_>) -> Vec<String> {
    if node.kind() != "function_item" {
        return Vec::new();
    }
    node.prev_all()
        .take_while(|sibling| is_attribute_or_comment(&sibling.kind()))
        .filter(|sibling| sibling.kind() == "attribute_item")
        .map(|attribute| compact(&attribute.text()))
        .collect()
}

fn is_live(attributes: &[String]) -> bool {
    !attributes.iter().any(|attribute| attribute.starts_with(IGNORE_ATTRIBUTE))
}

fn is_pause_call(node: &RustNode<'_>) -> bool {
    node.kind() == "call_expression"
        && node
            .field("function")
            .is_some_and(|function| compact(&function.text()).ends_with(PAUSE_CALL_SUFFIX))
}

fn is_attribute_or_comment(kind: &str) -> bool {
    matches!(kind, "attribute_item" | "line_comment" | "block_comment")
}

fn is_run_call(node: &RustNode<'_>) -> bool {
    node.kind() == "call_expression" && compact(&node.text()).ends_with(RUN_CALL_SUFFIX)
}

fn compact(text: &str) -> String {
    text.chars().filter(|character| !character.is_whitespace()).collect()
}
