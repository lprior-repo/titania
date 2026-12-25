use std::path::{Component, Path, PathBuf};

use ast_grep_core::{AstGrep, Node, tree_sitter::StrDoc};
use ast_grep_language::Rust;

use super::classify::TrustMarker;
use crate::rust_syntax::{blank_non_code, is_comment_kind};

const PRODUCTION: &str = "production";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileSignals {
    path_target: Option<String>,
    bindings: Vec<Option<String>>,
    assume_spec_lines: Vec<u32>,
    assume_lines: Vec<u32>,
    external_body_lines: Vec<u32>,
    admit_lines: Vec<u32>,
    trusted_lines: Vec<u32>,
    production_names: Vec<String>,
    production_ref_count: u32,
    proof_fn_count: u32,
    is_smoke: bool,
}

impl FileSignals {
    #[must_use]
    pub const fn has_path_attr(&self) -> bool {
        self.path_target.is_some()
    }

    #[must_use]
    pub fn path_target(&self) -> Option<&str> {
        self.path_target.as_deref()
    }

    #[must_use]
    pub fn marker_lines(&self, marker: TrustMarker) -> &[u32] {
        match marker {
            TrustMarker::AssumeSpecification => &self.assume_spec_lines,
            TrustMarker::Assume => &self.assume_lines,
            TrustMarker::ExternalBody => &self.external_body_lines,
            TrustMarker::Admit => &self.admit_lines,
            TrustMarker::Trusted => &self.trusted_lines,
        }
    }

    #[must_use]
    pub const fn production_ref_count(&self) -> u32 {
        self.production_ref_count
    }

    #[must_use]
    pub const fn proof_fn_count(&self) -> u32 {
        self.proof_fn_count
    }

    #[must_use]
    pub const fn is_smoke(&self) -> bool {
        self.is_smoke
    }

    #[must_use]
    pub fn declares_binding(&self) -> bool {
        !self.bindings.is_empty()
    }

    #[must_use]
    pub fn path_binds_production(&self, production_path: &str) -> bool {
        self.declares_binding()
            && self.bindings.iter().all(|target| target.as_deref() == Some(production_path))
    }

    #[must_use]
    pub fn references_production(&self, symbol: &str) -> bool {
        self.production_names
            .iter()
            .any(|name| name == "*" || symbol.rsplit("::").next() == Some(name.as_str()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedFile {
    path: String,
    signals: FileSignals,
}

impl ScannedFile {
    #[must_use]
    pub fn new(path: impl Into<String>, signals: FileSignals) -> Self {
        Self { path: path.into(), signals }
    }

    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    #[must_use]
    pub const fn signals(&self) -> &FileSignals {
        &self.signals
    }
}

#[must_use]
pub fn scan_proof_content(path: &str, content: &str) -> ScannedFile {
    let code = blank_non_code(content).replace("r#", "  ");
    let words = words(&code);
    let mut signals = FileSignals {
        is_smoke: path.contains("smoke") || content.contains("fixture-smoke"),
        ..FileSignals::default()
    };
    (0..words.len()).filter_map(|index| words.split_at_checked(index)).for_each(
        |(before, rest)| {
            note_marker(&mut signals, before, rest);
            note_references(&mut signals, rest);
        },
    );
    note_modules(&mut signals, path, content, &words);
    ScannedFile::new(path, signals)
}

type Word<'a> = (u32, &'a str);

const fn is_word_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn words(code: &str) -> Vec<Word<'_>> {
    code.lines()
        .zip(1_u32..)
        .flat_map(|(line, number)| line_words(line).map(move |word| (number, word)))
        .collect()
}

fn line_words(line: &str) -> impl Iterator<Item = &str> {
    line.split_inclusive(|ch| !is_word_char(ch))
        .flat_map(|piece| {
            let word = piece.trim_end_matches(|ch| !is_word_char(ch));
            [word, piece.trim_start_matches(is_word_char)]
        })
        .filter(|word| !word.trim().is_empty())
}

fn starts_with(words: &[Word<'_>], expected: &[&str]) -> bool {
    words.len() >= expected.len()
        && words.iter().zip(expected).all(|((_, word), wanted)| word == wanted)
}

fn note_marker(signals: &mut FileSignals, before: &[Word<'_>], rest: &[Word<'_>]) {
    let Some((line, word)) = rest.first() else {
        return;
    };
    match *word {
        "assume_specification" => signals.assume_spec_lines.push(*line),
        "assume" | "assume_" => signals.assume_lines.push(*line),
        "external_body" => signals.external_body_lines.push(*line),
        "admit" => signals.admit_lines.push(*line),
        "trusted" if follows_path(before) || inside_attribute(before) => {
            signals.trusted_lines.push(*line);
        }
        _ => {}
    }
}

fn follows_path(before: &[Word<'_>]) -> bool {
    before
        .len()
        .checked_sub(2)
        .and_then(|at| before.get(at..))
        .is_some_and(|last| starts_with(last, &[":", ":"]))
}

fn inside_attribute(before: &[Word<'_>]) -> bool {
    let Some(attribute) = before.rsplit(|(_, word)| *word == "#").next() else {
        return false;
    };
    attribute
        .iter()
        .skip_while(|(_, word)| *word == "!")
        .try_fold(0_usize, |depth, (_, word)| bracket_depth(depth, word))
        .is_some_and(|depth| depth > 0)
}

fn bracket_depth(depth: usize, word: &str) -> Option<usize> {
    let next = match word {
        "[" => depth.saturating_add(1),
        "]" => depth.saturating_sub(1),
        _ => depth,
    };
    (next > 0).then_some(next)
}

fn note_references(signals: &mut FileSignals, rest: &[Word<'_>]) {
    if starts_with(rest, &["proof", "fn"]) {
        signals.proof_fn_count = signals.proof_fn_count.saturating_add(1);
    }
    if starts_with(rest, &[PRODUCTION, ":", ":"]) {
        signals.production_ref_count = signals.production_ref_count.saturating_add(1);
        signals.production_names.extend(rest.iter().skip(1).map_while(imported_name));
    }
}

fn imported_name((_, word): &Word<'_>) -> Option<String> {
    let part = word.starts_with(is_word_char) || [":", "{", ",", "*"].contains(word);
    part.then(|| (*word).to_owned())
}

type SourceNode<'a> = Node<'a, StrDoc<Rust>>;

struct Module {
    production: bool,
    loads_file: bool,
    targets: Vec<String>,
}

fn note_modules(signals: &mut FileSignals, path: &str, content: &str, words: &[Word<'_>]) {
    let grep = AstGrep::new(content, Rust);
    let modules: Vec<Module> = grep
        .root()
        .dfs()
        .filter(|node| node.kind() == "mod_item")
        .map(|item| module(&item))
        .collect();
    signals.path_target = modules.iter().find_map(|module| module.targets.first().cloned());
    let named = modules.iter().filter(|module| module.production).count();
    let written = words.windows(2).filter(|pair| starts_with(pair, &["mod", PRODUCTION])).count();
    signals.bindings = modules
        .iter()
        .filter(|module| module.production || written == 0)
        .flat_map(|module| bindings(path, module))
        .chain((named < written).then_some(None))
        .collect();
}

fn module(item: &SourceNode<'_>) -> Module {
    let name = item.field("name").map(|name| name.text().trim_start_matches("r#").to_owned());
    let top_level = item.parent().is_some_and(|parent| parent.kind() == "source_file");
    Module {
        production: name.as_deref() == Some(PRODUCTION),
        loads_file: top_level && item.field("body").is_none(),
        targets: item
            .prev_all()
            .take_while(|node| node.kind() == "attribute_item" || is_comment_kind(&node.kind()))
            .filter(|node| node.kind() == "attribute_item")
            .filter_map(|node| attribute_target(&node.text()))
            .collect(),
    }
}

fn attribute_target(attribute: &str) -> Option<String> {
    let code = blank_non_code(attribute);
    let names_path = line_words(&code).any(|word| word == "path");
    let quoted = attribute.split_once('"').and_then(|(_, tail)| tail.rsplit_once('"'));
    quoted.filter(|_| names_path).map(|(target, _)| target.to_owned())
}

fn bindings(proof_path: &str, module: &Module) -> Vec<Option<String>> {
    if module.production && (module.targets.is_empty() || !module.loads_file) {
        return vec![None];
    }
    module.targets.iter().map(|target| resolve(proof_path, target)).collect()
}

fn resolve(proof_path: &str, target: &str) -> Option<String> {
    let joined = Path::new(proof_path).parent()?.join(target);
    let resolved = joined.components().try_fold(PathBuf::new(), push_component)?;
    resolved.to_str().map(str::to_owned)
}

fn push_component(mut path: PathBuf, component: Component<'_>) -> Option<PathBuf> {
    match component {
        Component::Normal(name) => {
            path.push(name);
            Some(path)
        }
        Component::CurDir => Some(path),
        Component::ParentDir => path.pop().then_some(path),
        Component::Prefix(_) | Component::RootDir => None,
    }
}
