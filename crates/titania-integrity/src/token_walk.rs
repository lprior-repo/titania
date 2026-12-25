use crate::{
    Violation,
    source::{is_test_attribute, is_test_module, is_test_path, line_of},
};
use proc_macro2::{Delimiter, Group, TokenStream, TokenTree};
use std::str::FromStr as _;
use syn::{Attribute, Lit, ext::IdentExt as _, parse::Parser as _};

pub const TEST_FOLDERS: &[&str] =
    &["tests", "benches", "examples", "fixtures", "fuzz", "verification"];
const CONTAINERS: &[&str] = &["mod", "impl", "trait"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Code,
    Macro,
    Attribute,
}

#[derive(Debug, Clone)]
pub struct Level {
    pub trees: Vec<TokenTree>,
    pub place: Place,
    pub macro_name: String,
    pub test: bool,
    pub scope: Option<usize>,
}

#[derive(Debug)]
pub struct Written {
    pub line: u32,
    pub inner: bool,
    pub meta: Meta,
}

#[derive(Debug)]
pub struct Meta {
    pub name: String,
    pub args: TokenStream,
    pub value: Option<TokenStream>,
}

const OUTSIDE: Level = Level {
    trees: Vec::new(),
    place: Place::Code,
    macro_name: String::new(),
    test: false,
    scope: None,
};

#[must_use]
pub fn levels(source: &str) -> Option<Vec<Level>> {
    let source = source.trim_start_matches('\u{FEFF}');
    let streams = [Some(source.to_owned()), without_shebang(source)]
        .into_iter()
        .flatten()
        .filter_map(|text| TokenStream::from_str(&text).ok())
        .collect::<Vec<_>>();
    (!streams.is_empty()).then(|| walk(streams))
}

fn without_shebang(source: &str) -> Option<String> {
    let rest = source.strip_prefix("#!").filter(|rest| !rest.trim_start().starts_with('['))?;
    rest.split_once('\n').map(|(_, code)| format!("\n{code}"))
}

#[must_use]
pub fn walk(streams: Vec<TokenStream>) -> Vec<Level> {
    let mut found: Vec<Level> = Vec::new();
    let mut pending =
        streams.into_iter().flat_map(|stream| open(OUTSIDE, stream)).collect::<Vec<_>>();
    while let Some(level) = pending.pop() {
        let scope = level.scope.or_else(|| (!is_container(&level)).then_some(found.len()));
        let level = Level { scope, ..level };
        pending.extend(children(&level));
        found.push(level);
    }
    found
}

fn is_container(level: &Level) -> bool {
    level.place == Place::Code
        && !has_ident(&level.trees, "fn")
        && CONTAINERS.iter().any(|word| has_ident(&level.trees, word))
}

fn children(level: &Level) -> Vec<Level> {
    tails_with_index(&level.trees)
        .filter_map(|(index, tail)| match tail.first() {
            Some(TokenTree::Group(group)) => Some((index, group)),
            _ => None,
        })
        .flat_map(|(index, group)| open(inside(level, index, group), group.stream()))
        .collect()
}

fn inside(level: &Level, index: usize, group: &Group) -> Level {
    let bracket = group.delimiter() == Delimiter::Bracket;
    let (place, macro_name) = match level.trees.get(..index) {
        Some([.., hash]) if bracket && is_punct(hash, '#') => (Place::Attribute, String::new()),
        Some([.., hash, bang]) if bracket && is_punct(hash, '#') && is_punct(bang, '!') => {
            (Place::Attribute, String::new())
        }
        Some(
            [.., TokenTree::Ident(name), bang]
            | [.., TokenTree::Ident(name), bang, TokenTree::Ident(_)],
        ) if is_punct(bang, '!') => (Place::Macro, name.unraw().to_string()),
        _ => (level.place, String::new()),
    };
    Level { trees: Vec::new(), place, macro_name, test: level.test, scope: level.scope }
}

fn open(outer: Level, stream: TokenStream) -> Vec<Level> {
    let trees = stream.into_iter().collect::<Vec<_>>();
    if outer.place != Place::Code {
        return vec![Level { trees, ..outer }];
    }
    trees
        .split_inclusive(ends_item)
        .map(|item| Level {
            trees: item.to_vec(),
            test: outer.test || is_test_item(item),
            ..outer.clone()
        })
        .collect()
}

fn ends_item(tree: &TokenTree) -> bool {
    is_punct(tree, ';') || is_brace(tree)
}

fn is_test_item(trees: &[TokenTree]) -> bool {
    (has_ident(trees, "mod") && is_test_module(&outer_attributes(trees)))
        || (has_ident(trees, "fn") && outer_attributes(trees).iter().any(is_test_attribute))
}

fn outer_attributes(trees: &[TokenTree]) -> Vec<Attribute> {
    let written = tails(trees)
        .filter_map(|tail| match tail {
            [hash, body, ..] if is_punct(hash, '#') && is_bracket(body) => {
                Some([hash.clone(), body.clone()])
            }
            _ => None,
        })
        .flatten()
        .collect::<TokenStream>();
    Attribute::parse_outer.parse2(written).into_iter().flatten().collect()
}

#[must_use]
pub fn is_test_attribute_name(name: &str) -> bool {
    TokenStream::from_str(&format!("#[{name}]"))
        .map(|written| Attribute::parse_outer.parse2(written))
        .is_ok_and(|parsed| parsed.into_iter().flatten().any(|found| is_test_attribute(&found)))
}

#[must_use]
pub fn attributes(trees: &[TokenTree]) -> Vec<Written> {
    tails(trees)
        .filter_map(|tail| match tail {
            [hash, TokenTree::Group(body), ..]
                if is_punct(hash, '#') && body.delimiter() == Delimiter::Bracket =>
            {
                Some((hash, false, body))
            }
            [hash, bang, TokenTree::Group(body), ..]
                if is_punct(hash, '#')
                    && is_punct(bang, '!')
                    && body.delimiter() == Delimiter::Bracket =>
            {
                Some((hash, true, body))
            }
            _ => None,
        })
        .map(|(hash, inner, body)| Written {
            line: line(hash),
            inner,
            meta: Meta::read(body.stream()),
        })
        .collect()
}

impl Meta {
    #[must_use]
    pub fn read(stream: TokenStream) -> Self {
        let trees = without_unsafe(stream);
        let (path, rest) = trees.split_at(
            trees
                .iter()
                .take_while(|tree| is_punct(tree, ':') || matches!(tree, TokenTree::Ident(_)))
                .count(),
        );
        let names = path.iter().filter_map(ident).collect::<Vec<_>>();
        let name = match names.as_slice() {
            [root, .., last] if root == "core" || root == "std" => last.clone(),
            _ => names.join("::"),
        };
        let args = match rest {
            [TokenTree::Group(group), ..] => group.stream(),
            _ => TokenStream::new(),
        };
        let value = match rest {
            [eq, value @ ..] if is_punct(eq, '=') => Some(value.iter().cloned().collect()),
            _ => None,
        };
        Self { name, args, value }
    }
}

fn without_unsafe(stream: TokenStream) -> Vec<TokenTree> {
    let trees = stream.into_iter().collect::<Vec<_>>();
    match trees.as_slice() {
        [word, TokenTree::Group(inner)] if is_ident(word, "unsafe") => {
            inner.stream().into_iter().collect()
        }
        _ => trees,
    }
}

pub fn tails(trees: &[TokenTree]) -> impl Iterator<Item = &[TokenTree]> {
    tails_with_index(trees).map(|(_, tail)| tail)
}

fn tails_with_index(trees: &[TokenTree]) -> impl Iterator<Item = (usize, &[TokenTree])> {
    trees.iter().enumerate().filter_map(|(index, _)| Some((index, trees.get(index..)?)))
}

#[must_use]
pub fn split_commas(stream: TokenStream) -> Vec<TokenStream> {
    let trees = stream.into_iter().collect::<Vec<_>>();
    let parts = trees.split(is_comma).map(|part| part.iter().cloned().collect::<TokenStream>());
    let parts = parts.collect::<Vec<_>>();
    match parts.as_slice() {
        [rest @ .., last] if last.is_empty() => rest.to_vec(),
        _ => parts,
    }
}

#[must_use]
pub fn literal_text(tree: &TokenTree) -> Option<String> {
    let TokenTree::Literal(literal) = tree else { return None };
    match Lit::new(literal.clone()) {
        Lit::Str(text) => Some(text.value()),
        Lit::ByteStr(bytes) => Some(String::from_utf8_lossy(&bytes.value()).into_owned()),
        _ => None,
    }
}

#[must_use]
pub fn line(tree: &TokenTree) -> u32 {
    line_of(tree.span())
}

#[must_use]
pub fn ident(tree: &TokenTree) -> Option<String> {
    match tree {
        TokenTree::Ident(name) => Some(name.unraw().to_string()),
        _ => None,
    }
}

#[must_use]
pub fn is_ident(tree: &TokenTree, word: &str) -> bool {
    matches!(tree, TokenTree::Ident(name) if name.unraw() == word)
}

#[must_use]
pub fn has_ident(trees: &[TokenTree], word: &str) -> bool {
    trees.iter().any(|tree| is_ident(tree, word))
}

#[must_use]
pub fn is_punct(tree: &TokenTree, symbol: char) -> bool {
    matches!(tree, TokenTree::Punct(punct) if punct.as_char() == symbol)
}

#[must_use]
pub fn is_comma(tree: &TokenTree) -> bool {
    is_punct(tree, ',')
}

#[must_use]
pub fn is_brace(tree: &TokenTree) -> bool {
    matches!(tree, TokenTree::Group(group) if group.delimiter() == Delimiter::Brace)
}

fn is_bracket(tree: &TokenTree) -> bool {
    matches!(tree, TokenTree::Group(group) if group.delimiter() == Delimiter::Bracket)
}

#[must_use]
pub fn is_production_file(path: &str) -> bool {
    let build_script =
        path.rsplit('/').next() == Some("build.rs") && !path.split('/').any(|part| part == "src");
    !is_test_path(path) && !build_script
}

#[must_use]
pub fn ordered(mut found: Vec<Violation>) -> Vec<Violation> {
    found.sort_by(|a, b| (a.line, a.rule, &a.message).cmp(&(b.line, b.rule, &b.message)));
    found.dedup();
    found
}

#[must_use]
pub fn components(path: &str) -> Vec<&str> {
    path.split(['/', '\\']).filter(|part| !part.is_empty() && *part != ".").collect()
}

#[must_use]
pub fn folder_names(path: &str) -> Vec<&str> {
    components(path).split_last().map_or_else(Vec::new, |(_, folders)| folders.to_vec())
}

#[must_use]
pub fn resolve<'a>(path: &'a str, text: &'a str) -> Option<Vec<&'a str>> {
    components(text).into_iter().try_fold(folder_names(path), enter)
}

fn enter<'a>(mut parts: Vec<&'a str>, part: &'a str) -> Option<Vec<&'a str>> {
    if part == ".." {
        return parts.pop().map(|_| parts);
    }
    parts.push(part);
    Some(parts)
}

#[must_use]
pub fn is_skipped_folder(part: &str) -> bool {
    part == "target" || (part.starts_with('.') && part != "..")
}
