use std::{
    ffi::OsStr,
    ops::Range,
    path::{Component, Path, PathBuf},
};

use ast_grep_core::{AstGrep, Node, tree_sitter::StrDoc};
use ast_grep_language::Rust;

type RustNode<'r> = Node<'r, StrDoc<Rust>>;

const SOURCE_ROOT: &str = "src";
const BIN_DIR: &str = "bin";
const MODULE_ROOT_STEMS: &[&str] = &["lib", "main", "mod"];
const NET_TYPES: &[&str] = &[
    "TcpStream",
    "TcpListener",
    "TcpSocket",
    "UdpSocket",
    "UnixStream",
    "UnixListener",
    "UnixDatagram",
];
const NET_CRATES: &[&str] = &["hyper", "hyper_util", "reqwest", "tonic", "h2", "quinn", "axum"];
const NET_MODULE: &str = "tokio::net";
const CLOCK_MODULE: &str = "tokio::time";
const TOKIO_TREE: &str = "tokio::{";
const TIME_SEGMENT: &str = "time";
const TEST_TOKEN: &str = "test";
const NEGATED_CFG: &str = "not(";
const CFG_PREFIXES: &[&str] = &["#[cfg(", "#![cfg("];
const TEST_ATTRIBUTE: &str = "#[test]";
const TOKIO_TEST_ATTRIBUTE: &str = "#[tokio::test";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Exposure {
    Untimed,
    Clock,
    Network,
}

pub(super) struct Source {
    pub(super) path: PathBuf,
    pub(super) text: String,
}

#[must_use]
pub(super) fn is_runtime_path(path: &Path) -> bool {
    path.components().next() == Some(Component::Normal(OsStr::new(SOURCE_ROOT)))
}

#[must_use]
pub(super) fn runtime_exposure(sources: &[Source]) -> Exposure {
    let runtime: Vec<&Source> =
        sources.iter().filter(|source| is_runtime_path(&source.path)).collect();
    let gated: Vec<PathBuf> = runtime.iter().flat_map(|source| test_module_bases(source)).collect();
    runtime
        .into_iter()
        .filter(|source| !gated.iter().any(|base| is_inside(&source.path, base)))
        .map(|source| file_exposure(&source.text))
        .fold(Exposure::Untimed, Exposure::max)
}

fn is_inside(path: &Path, base: &Path) -> bool {
    path == base.with_extension("rs") || path.starts_with(base)
}

fn test_module_bases(source: &Source) -> Vec<PathBuf> {
    let grep = AstGrep::new(source.text.as_str(), Rust);
    let root = grep.root();
    let gated = gated_ranges(&root);
    let directory = module_directory(&source.path);
    root.dfs()
        .filter(|node| node.kind() == "mod_item" && node.field("body").is_none())
        .filter(|node| in_ranges(&gated, &node.range()))
        .filter_map(|node| module_base(&directory, &node))
        .collect()
}

fn module_base(directory: &Path, node: &RustNode<'_>) -> Option<PathBuf> {
    let name = node.field("name")?.text().to_string();
    let mut enclosing: Vec<String> = node
        .ancestors()
        .filter(|ancestor| ancestor.kind() == "mod_item")
        .filter_map(|ancestor| ancestor.field("name").map(|inline| inline.text().to_string()))
        .collect();
    enclosing.reverse();
    let nested = enclosing.iter().fold(directory.to_path_buf(), |path, inline| path.join(inline));
    Some(nested.join(name))
}

fn module_directory(path: &Path) -> PathBuf {
    let parent = path.parent().map_or_else(PathBuf::new, Path::to_path_buf);
    let stem = path.file_stem().and_then(OsStr::to_str).map_or_else(String::new, str::to_owned);
    let is_root = MODULE_ROOT_STEMS.contains(&stem.as_str())
        || parent.file_name() == Some(OsStr::new(BIN_DIR));
    if is_root { parent } else { parent.join(stem) }
}

fn file_exposure(text: &str) -> Exposure {
    let grep = AstGrep::new(text, Rust);
    let root = grep.root();
    let gated = gated_ranges(&root);
    root.dfs()
        .filter(|node| !in_ranges(&gated, &node.range()))
        .map(|node| node_exposure(&node))
        .fold(Exposure::Untimed, Exposure::max)
}

fn gated_ranges(root: &RustNode<'_>) -> Vec<Range<usize>> {
    root.dfs()
        .filter(|node| is_gating_attribute(node))
        .filter_map(|attribute| gated_range(root, &attribute))
        .collect()
}

fn gated_range(root: &RustNode<'_>, attribute: &RustNode<'_>) -> Option<Range<usize>> {
    if attribute.kind() == "inner_attribute_item" {
        return Some(attribute.parent().map_or_else(|| root.range(), |scope| scope.range()));
    }
    attribute
        .next_all()
        .find(|sibling| {
            !matches!(sibling.kind().as_ref(), "attribute_item" | "line_comment" | "block_comment")
        })
        .map(|item| item.range())
}

fn is_gating_attribute(node: &RustNode<'_>) -> bool {
    if !matches!(node.kind().as_ref(), "attribute_item" | "inner_attribute_item") {
        return false;
    }
    let text = compact(&node.text());
    text == TEST_ATTRIBUTE || text.starts_with(TOKIO_TEST_ATTRIBUTE) || is_test_cfg(&text)
}

fn is_test_cfg(attribute: &str) -> bool {
    CFG_PREFIXES.iter().any(|prefix| attribute.starts_with(prefix))
        && !attribute.contains(NEGATED_CFG)
        && tokens(&without_strings(attribute)).any(|token| token == TEST_TOKEN)
}

fn without_strings(text: &str) -> String {
    text.split('"').step_by(2).collect()
}

fn in_ranges(ranges: &[Range<usize>], range: &Range<usize>) -> bool {
    ranges.iter().any(|outer| outer.start <= range.start && range.end <= outer.end)
}

fn node_exposure(node: &RustNode<'_>) -> Exposure {
    let kind = node.kind();
    match kind.as_ref() {
        "identifier" | "type_identifier" if NET_TYPES.contains(&node.text().as_ref()) => {
            Exposure::Network
        }
        "scoped_identifier" | "scoped_type_identifier" => path_exposure(&compact(&node.text())),
        "use_declaration" => node
            .field("argument")
            .map_or(Exposure::Untimed, |tree| use_exposure(&compact(&tree.text()))),
        "token_tree" => tree_exposure(&compact(&node.text())),
        _ => Exposure::Untimed,
    }
}

fn path_exposure(path: &str) -> Exposure {
    let path = path.trim_start_matches("::");
    if path.starts_with(NET_MODULE) || names_net_crate(path) {
        Exposure::Network
    } else if path.starts_with(CLOCK_MODULE) {
        Exposure::Clock
    } else {
        Exposure::Untimed
    }
}

fn use_exposure(tree: &str) -> Exposure {
    let tree = tree.trim_start_matches("::");
    let path = path_exposure(tree);
    if path == Exposure::Untimed
        && tree.starts_with(TOKIO_TREE)
        && tokens(tree).any(|token| token == TIME_SEGMENT)
    {
        return Exposure::Clock;
    }
    path
}

fn tree_exposure(tree: &str) -> Exposure {
    if tree.contains(&format!("{NET_MODULE}::")) {
        Exposure::Network
    } else if tree.contains(&format!("{CLOCK_MODULE}::")) {
        Exposure::Clock
    } else {
        Exposure::Untimed
    }
}

fn names_net_crate(path: &str) -> bool {
    path.split("::")
        .next()
        .is_some_and(|first| NET_CRATES.contains(&first) && path.len() > first.len())
}

fn tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|character: char| !(character.is_alphanumeric() || character == '_'))
        .filter(|token| !token.is_empty())
}

fn compact(text: &str) -> String {
    text.chars().filter(|character| !character.is_whitespace()).collect()
}
