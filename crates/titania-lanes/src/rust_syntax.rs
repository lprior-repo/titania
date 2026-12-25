use std::ops::Range;

use ast_grep_core::{AstGrep, tree_sitter::StrDoc};
use ast_grep_language::Rust;

const COMMENT_KINDS: &[&str] = &["line_comment", "block_comment"];

const NON_CODE_KINDS: &[&str] = &[
    "line_comment",
    "block_comment",
    "string_literal",
    "raw_string_literal",
    "byte_string_literal",
    "raw_byte_string_literal",
    "c_string_literal",
    "raw_c_string_literal",
    "char_literal",
    "byte_literal",
];

const KEYWORDS: &[&str] = &[
    "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "do", "dyn",
    "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if", "impl", "in", "let",
    "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref", "return",
    "static", "struct", "trait", "true", "try", "type", "typeof", "unsafe", "unsized", "use",
    "virtual", "where", "while", "yield",
];

#[must_use]
pub fn plain_identifiers(source: &str) -> String {
    let mut parts = source.split("r#");
    let first = parts.next().map_or_else(String::new, str::to_owned);
    parts.fold(first, |mut out, part| {
        out.push_str(plain_prefix(&out, part));
        out.push_str(part);
        out
    })
}

fn plain_prefix(before: &str, after: &str) -> &'static str {
    let name = after.split(|ch| !is_identifier_char(ch)).next().map_or("", |name| name);
    let glued = before.chars().next_back().is_some_and(|ch| ch == '\'' || is_identifier_char(ch));
    match (name, glued) {
        ("", _) | (_, true) => "r#",
        _ if KEYWORDS.contains(&name) => "r_",
        _ => "  ",
    }
}

fn is_identifier_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

#[must_use]
pub fn is_comment_kind(kind: &str) -> bool {
    COMMENT_KINDS.contains(&kind)
}

#[must_use]
pub fn is_non_code_kind(kind: &str) -> bool {
    NON_CODE_KINDS.contains(&kind)
}

#[must_use]
pub fn blank_non_code(source: &str) -> String {
    let grep = AstGrep::new(source, Rust);
    blank_non_code_from_ast(source, &grep)
}

#[must_use]
pub fn blank_non_code_from_ast(source: &str, grep: &AstGrep<StrDoc<Rust>>) -> String {
    blank_matching_nodes_in_ast(source, grep, is_non_code_kind)
}

#[must_use]
pub fn blank_comments(source: &str) -> String {
    let grep = AstGrep::new(source, Rust);
    blank_comments_from_ast(source, &grep)
}

#[must_use]
pub fn blank_comments_from_ast(source: &str, grep: &AstGrep<StrDoc<Rust>>) -> String {
    blank_matching_nodes_in_ast(source, grep, is_comment_kind)
}

fn blank_matching_nodes_in_ast(
    source: &str,
    grep: &AstGrep<StrDoc<Rust>>,
    predicate: fn(&str) -> bool,
) -> String {
    let mut ranges: Vec<Range<usize>> = grep
        .root()
        .dfs()
        .filter(|node| predicate(node.kind().as_ref()))
        .map(|node| node.range())
        .collect();
    if ranges.is_empty() {
        return source.to_owned();
    }
    let merged = merge_ranges(&mut ranges);
    apply_blanking(source, &merged)
}

fn merge_ranges(ranges: &mut [Range<usize>]) -> Vec<Range<usize>> {
    ranges.sort_by_key(|range| (range.start, range.end));
    ranges.iter().cloned().fold(Vec::with_capacity(ranges.len()), push_merged_range)
}

fn push_merged_range(mut merged: Vec<Range<usize>>, range: Range<usize>) -> Vec<Range<usize>> {
    match merged.last_mut() {
        Some(last) if range.start <= last.end => {
            last.end = last.end.max(range.end);
        }
        Some(_) | None => merged.push(range),
    }
    merged
}

fn apply_blanking(source: &str, ranges: &[Range<usize>]) -> String {
    let mut out = String::with_capacity(source.len());
    let cursor =
        ranges.iter().fold(0usize, |pos, range| apply_one_range(source, &mut out, pos, range));
    out.push_str(source.get(cursor..).map_or("", |tail| tail));
    out
}

fn apply_one_range(source: &str, out: &mut String, cursor: usize, range: &Range<usize>) -> usize {
    out.push_str(source.get(cursor..range.start).map_or("", |prefix| prefix));
    push_blanked_segment(out, source.get(range.start..range.end).map_or("", |seg| seg));
    range.end
}

fn push_blanked_segment(out: &mut String, segment: &str) {
    segment.chars().for_each(|ch| push_blanked_char(out, ch));
}

fn push_blanked_char(out: &mut String, ch: char) {
    match ch {
        '\n' | '\r' => out.push(ch),
        other => out.extend(std::iter::repeat_n(' ', other.len_utf8())),
    }
}

#[cfg(test)]
mod tests {
    use super::plain_identifiers;

    #[test]
    fn raw_identifiers_become_plain_names_of_the_same_length() {
        for (raw, plain) in [
            ("#[r#allow(x)]", "#[  allow(x)]"),
            ("r#loop(1)", "r_loop(1)"),
            ("std::r#fs::r#read", "std::  fs::  read"),
        ] {
            assert_eq!(plain_identifiers(raw), plain);
        }
    }

    #[test]
    fn raw_strings_lifetimes_and_longer_words_are_left_alone() {
        for text in ["r#\"a\"#", "br#\"a\"#", "'r#a", "var#x", "r##\"r#\"##", ""] {
            assert_eq!(plain_identifiers(text), text);
        }
    }
}
