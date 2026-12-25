use crate::{
    Change,
    rule::{Rule, Violation},
    source::{is_rust, line_of},
};
use proc_macro2::{Delimiter, Group, TokenStream, TokenTree};
use std::collections::BTreeMap;
use syn::ext::IdentExt as _;

type Frame = (proc_macro2::token_stream::IntoIter, Option<Tok>);

const VERUS_ATTRS: &str = "external_body external external_fn_specification external_type_specification truncate exec_allows_no_decreases_clause assume_termination loop_isolation";
const BARE_ATTRS: &str =
    "external_body external external_fn_specification external_type_specification trusted";
const FLUX_ATTRS: &str = "trusted trusted_impl ignore should_fail extern_spec";
const KANI_ATTRS: &str = "stub stub_verified should_panic";
const KANI_IMPORTED: &str = "stub stub_verified";
const CLAUSE_KINDS: &str = "requires ensures recommends invariant decreases";
const ATTR_CONTRACTS: &str = "requires ensures modifies unwind proof_for_contract sig spec refined_by invariant field variant";
const BARE_CONTRACTS: &str = "requires ensures sig spec refined_by";
const PROVERS: &str = "kani flux flux_rs vstd";
const ITEM_KEYWORDS: &str = "fn struct enum union trait mod static type const";
const BLOCK_EDGES: &str = "; { }";
const CLOSERS: &str = "{ ; ) ] }";
const CONSTANT_WORDS: &str = "true false Some None Ok Err std core hint black_box";
const KANI_BOUND: &str = "kani::assume";
pub(crate) type Table = &'static [(&'static str, &'static [&'static str])];

const CALLS: Table = &[
    ("assume", &["assume", "("]),
    ("assume", &["assume", "as"]),
    ("admit", &["admit", "("]),
    ("admit", &["admit", "as"]),
    ("assume_specification", &["assume_specification"]),
    ("axiom", &["axiom", "fn"]),
    (KANI_BOUND, &["kani", ":", ":", "assume"]),
    (KANI_BOUND, &["any_where", "("]),
    (KANI_BOUND, &["any_where", ":"]),
    (KANI_BOUND, &["any_where", "as"]),
];
const PROOF_MARKERS: &[&[&str]] =
    &[&["kani", ":", ":", "proof"], &["proof", "fn"], &["verus", "!"]];

pub(crate) struct Tok {
    pub(crate) text: String,
    pub(crate) line: u32,
}

struct Attribute<'a> {
    at: usize,
    path: Vec<&'a str>,
    args: &'a [Tok],
    condition: String,
}

struct Claim {
    owner: String,
    text: String,
    place: String,
    line: u32,
}

struct Escape {
    key: String,
    claim: Claim,
}

impl Claim {
    fn is_same(&self, other: &Self) -> bool {
        (&self.owner, &self.text, &self.place) == (&other.owner, &other.text, &other.place)
    }
}

fn word(list: &'static str, text: &str) -> Option<&'static str> {
    list.split(' ').find(|known| *known == text)
}

const fn separator(first_or_glued: bool) -> &'static str {
    if first_or_glued { "" } else { " " }
}

fn render<'a>(toks: impl IntoIterator<Item = &'a Tok>) -> String {
    toks.into_iter()
        .fold((String::new(), false), |(mut acc, prev), tok| {
            let punct = tok.text.chars().all(|c| c.is_ascii_punctuation());
            acc.push_str(separator(acc.is_empty() || (prev && punct)));
            acc.push_str(&tok.text);
            (acc, punct)
        })
        .0
}

pub(crate) fn is_constant(text: &str) -> bool {
    !text.is_empty()
        && !text.contains(['"', '\''])
        && text
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .filter(|part| is_name(part))
            .all(|part| word(CONSTANT_WORDS, part).is_some())
}

#[must_use]
pub fn review(change: &Change<'_>) -> Vec<Violation> {
    if !is_rust(change.path) {
        return Vec::new();
    }
    let before: Vec<Tok> = change.before.and_then(tokenize).into_iter().flatten().collect();
    change.after.map_or_else(
        || deleted_file(change.path, &before),
        |text| changed(change.path, &before, text),
    )
}

fn changed(path: &str, before: &[Tok], text: &str) -> Vec<Violation> {
    tokenize(text).map_or_else(Vec::new, |after| {
        [escape_violations(path, before, &after), contract_violations(path, before, &after)]
            .concat()
    })
}

pub(crate) fn tokenize(text: &str) -> Option<Vec<Tok>> {
    let Ok(stream) = text.parse::<TokenStream>() else {
        return None;
    };
    Some(flatten(stream))
}

pub(crate) fn flatten(stream: TokenStream) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut stack: Vec<Frame> = vec![(stream.into_iter(), None)];
    while let Some((iter, _)) = stack.last_mut() {
        match iter.next() {
            Some(TokenTree::Group(group)) => enter(&mut stack, &mut out, &group),
            Some(tree) => out.push(single(&tree)),
            None => out.extend(stack.pop().and_then(|(_, close)| close)),
        }
    }
    out
}

fn single(tree: &TokenTree) -> Tok {
    let text = match tree {
        TokenTree::Ident(ident) => ident.unraw().to_string(),
        other => other.to_string(),
    };
    Tok { text, line: line_of(tree.span()) }
}

fn enter(stack: &mut Vec<Frame>, out: &mut Vec<Tok>, group: &Group) {
    let stream = group.stream().into_iter();
    let (open, close) = match group.delimiter() {
        Delimiter::Parenthesis => ("(", ")"),
        Delimiter::Brace => ("{", "}"),
        Delimiter::Bracket => ("[", "]"),
        Delimiter::None => return stack.push((stream, None)),
    };
    out.push(Tok { text: open.to_owned(), line: line_of(group.span_open()) });
    stack.push((stream, Some(Tok { text: close.to_owned(), line: line_of(group.span_close()) })));
}

pub(crate) fn tail(toks: &[Tok], from: usize) -> &[Tok] {
    toks.get(from..).map_or(&[][..], |rest| rest)
}

pub(crate) fn text_at(toks: &[Tok], at: usize) -> &str {
    toks.get(at).map_or("", |tok| tok.text.as_str())
}

pub(crate) fn line_at(toks: &[Tok], at: usize) -> u32 {
    toks.get(at).map_or(0, |tok| tok.line)
}

fn depth_step(depth: usize, text: &str) -> usize {
    match text {
        "(" | "[" | "{" => depth.saturating_add(1),
        ")" | "]" | "}" => depth.saturating_sub(1),
        _ => depth,
    }
}

pub(crate) fn until<'a>(rest: &'a [Tok], closers: &[&str]) -> &'a [Tok] {
    let mut depth = 0_usize;
    let end = rest.iter().position(|tok| {
        let ends = depth == 0 && closers.contains(&tok.text.as_str());
        depth = depth_step(depth, &tok.text);
        ends
    });
    end.and_then(|end| rest.get(..end)).map_or(rest, |front| front)
}

pub(crate) fn starts(toks: &[Tok], seq: &[&str]) -> Vec<usize> {
    toks.windows(seq.len())
        .enumerate()
        .filter(|(_, window)| window.iter().zip(seq).all(|(tok, want)| tok.text == *want))
        .map(|(at, _)| at)
        .collect()
}

fn attributes(toks: &[Tok]) -> Vec<Attribute<'_>> {
    let outer = starts(toks, &["#", "["]).into_iter().map(|at| (at, 2));
    let inner = starts(toks, &["#", "!", "["]).into_iter().map(|at| (at, 3));
    outer
        .chain(inner)
        .flat_map(|(at, skip)| {
            attributes_in(at, until(tail(toks, at.saturating_add(skip)), &["]"]))
        })
        .collect()
}

fn attributes_in(at: usize, body: &[Tok]) -> Vec<Attribute<'_>> {
    if text_at(body, 0) != "cfg_attr" {
        return vec![attribute(at, body, String::new())];
    }
    let condition = render(until(tail(body, 2), &[","]));
    starts(body, &[","])
        .into_iter()
        .map(|comma| until(tail(body, comma.saturating_add(1)), &[",", ")"]))
        .map(|inner| attribute(at, inner, condition.clone()))
        .collect()
}

pub(crate) fn is_name(text: &str) -> bool {
    text.starts_with(|c: char| c.is_alphabetic() || c == '_') && !text.contains(['"', '\''])
}

fn attribute(at: usize, body: &[Tok], condition: String) -> Attribute<'_> {
    let path: Vec<&Tok> =
        body.iter().take_while(|tok| tok.text == ":" || is_name(&tok.text)).collect();
    let args = tail(body, path.len());
    let path = path.iter().map(|tok| tok.text.as_str()).filter(|text| *text != ":").collect();
    Attribute { at, path, args, condition }
}

fn is_verus(text: &str) -> bool {
    text.starts_with("verus") || text == "vstd"
}

fn has_prover(toks: &[Tok]) -> bool {
    toks.iter().any(|tok| is_verus(&tok.text) || tok.text == "kani")
}

fn attribute_keys(attribute: &Attribute<'_>, prover: bool) -> Vec<String> {
    let own = |name: &&str, list| word(list, name).map(str::to_owned).into_iter().collect();
    let inside = |list| {
        attribute.args.iter().filter_map(|tok| word(list, &tok.text)).map(str::to_owned).collect()
    };
    match attribute.path.as_slice() {
        ["flux" | "flux_rs", .., "flux"] => inside(FLUX_ATTRS),
        [.., "verifier" | "verus_verify"] => inside(VERUS_ATTRS),
        ["kani", .., name] => {
            word(KANI_ATTRS, name).map(|name| format!("kani::{name}")).into_iter().collect()
        }
        ["flux" | "flux_rs", .., name] => own(name, FLUX_ATTRS),
        [.., "verifier", name] => own(name, VERUS_ATTRS),
        [name] if prover && word(KANI_IMPORTED, name).is_some() => own(name, KANI_IMPORTED),
        [name] => own(name, BARE_ATTRS),
        _ => Vec::new(),
    }
}

fn block_name(header: &[&str]) -> String {
    let start = header.iter().position(|text| matches!(*text, "impl" | "mod" | "trait"));
    start
        .filter(|_| !header.contains(&"fn"))
        .and_then(|start| header.get(start..))
        .map_or_else(String::new, |name| format!("{}::", name.join(" ")))
}

fn place(toks: &[Tok], at: usize) -> String {
    let mut open: Vec<String> = Vec::new();
    let mut header: Vec<&str> = Vec::new();
    for tok in toks.iter().take(at) {
        match tok.text.as_str() {
            "{" => open.push(block_name(&std::mem::take(&mut header))),
            "}" => header.truncate(open.pop().map_or(0, |_| 0)),
            ";" => header.clear(),
            text => header.push(text),
        }
    }
    open.concat()
}

fn enclosing_fn(toks: &[Tok], at: usize) -> String {
    let before = toks.get(..at).map_or(toks, |before| before);
    before
        .windows(2)
        .rev()
        .find(|pair| text_at(pair, 0) == "fn" && is_name(text_at(pair, 1)))
        .map_or_else(String::new, |pair| text_at(pair, 1).to_owned())
}

fn names_item(pair: &[Tok]) -> bool {
    let name = text_at(pair, 1);
    word(ITEM_KEYWORDS, text_at(pair, 0)).is_some() && name != "fn" && is_name(name)
}

fn next_item(toks: &[Tok], at: usize) -> String {
    tail(toks, at)
        .windows(2)
        .find(|pair| names_item(pair))
        .map_or_else(String::new, |pair| text_at(pair, 1).to_owned())
}

fn is_free_call(toks: &[Tok], at: usize, seq: &[&str]) -> bool {
    let preceding: Vec<&str> = toks.get(..at).map_or_else(Vec::new, |before| {
        before.iter().rev().take(3).map(|tok| tok.text.as_str()).collect()
    });
    let imports_only = seq.len() == 4 && text_at(toks, at.saturating_add(seq.len())) != "as";
    match preceding.as_slice() {
        ["." | "fn", ..] => false,
        ["use", ..] => !imports_only,
        [":", ":", "kani", ..] => seq.first() == Some(&"any_where"),
        _ => true,
    }
}

fn condition(toks: &[Tok], at: usize) -> String {
    let rest = tail(toks, at);
    let open = starts(rest, &["("]).first().map_or(rest.len(), |open| open.saturating_add(1));
    let args = until(tail(rest, open), &[")"]);
    let body = args.iter().rposition(|tok| tok.text == "|").map_or(0, |bar| bar.saturating_add(1));
    render(tail(args, body))
}

fn is_ordinary_bound(before: &[Tok], after: &[Tok], at: usize, escape: &Escape) -> bool {
    let bound = escape.key == KANI_BOUND
        || (escape.key == "assume" && !after.iter().any(|tok| is_verus(&tok.text)));
    let called = tail(after, at)
        .iter()
        .find(|tok| !matches!(tok.text.as_str(), "kani" | "assume" | "any_where" | ":"))
        .is_some_and(|tok| matches!(tok.text.as_str(), "(" | "<"));
    let owner = &escape.claim.owner;
    let existed = starts(before, &["fn", owner])
        .into_iter()
        .any(|found| place(before, found) == escape.claim.place);
    bound
        && called
        && !owner.is_empty()
        && !existed
        && !starts(after, &["kani", ":", ":", "proof"]).is_empty()
        && !is_constant(&condition(after, at))
}

fn call_escapes(toks: &[Tok]) -> Vec<(usize, Escape)> {
    CALLS
        .iter()
        .flat_map(|(key, seq)| {
            starts(toks, seq)
                .into_iter()
                .filter(|&at| is_free_call(toks, at, seq))
                .map(|at| (at, call_escape(toks, at, key)))
        })
        .collect()
}

fn call_escape(toks: &[Tok], at: usize, key: &str) -> Escape {
    let claim = Claim {
        owner: enclosing_fn(toks, at),
        text: render(until(tail(toks, at), &[";", "}"])),
        place: place(toks, at),
        line: line_at(toks, at),
    };
    Escape { key: key.to_owned(), claim }
}

fn attribute_escapes(toks: &[Tok], prover: bool) -> Vec<(usize, Escape)> {
    attributes(toks)
        .iter()
        .flat_map(|attribute| {
            attribute_keys(attribute, prover).into_iter().map(move |key| (attribute, key))
        })
        .map(|(attribute, key)| {
            let claim = attribute_claim(toks, attribute, render(attribute.args));
            (attribute.at, Escape { key, claim })
        })
        .collect()
}

fn escapes(toks: &[Tok]) -> Vec<(usize, Escape)> {
    let prover = has_prover(toks);
    let calls = if prover { call_escapes(toks) } else { Vec::new() };
    let mut found: Vec<(usize, Escape)> =
        calls.into_iter().chain(attribute_escapes(toks, prover)).collect();
    found.sort_by_key(|(at, _)| *at);
    found
}

fn escape_violations(path: &str, before: &[Tok], after: &[Tok]) -> Vec<Violation> {
    let mut pool = escapes(before);
    escapes(after)
        .into_iter()
        .filter(|(at, escape)| !is_ordinary_bound(before, after, *at, escape))
        .filter(|(_, escape)| {
            let kept = pool
                .iter()
                .position(|(_, old)| old.key == escape.key && old.claim.is_same(&escape.claim));
            kept.map(|index| drop(pool.swap_remove(index))).is_none()
        })
        .map(|(_, escape)| escape_violation(path, &escape.key, escape.claim.line))
        .collect()
}

fn escape_violation(path: &str, key: &str, line: u32) -> Violation {
    Violation::new(
        Rule::ProofEscape,
        path,
        line,
        format!(
            "Proof escape `{key}` was added; remove it and prove the property with checked specs, because this escape skips verification."
        ),
    )
}

fn clause_parts(rest: &[Tok]) -> Vec<String> {
    let edges: Vec<&str> = CLAUSE_KINDS.split(' ').chain(CLOSERS.split(' ')).collect();
    let clause = until(rest, &edges);
    let mut starts_at: Vec<usize> = vec![0];
    let mut depth = 0_usize;
    for (at, tok) in clause.iter().enumerate() {
        starts_at.extend((depth == 0 && tok.text == ",").then(|| at.saturating_add(1)));
        depth = depth_step(depth, &tok.text);
    }
    starts_at
        .into_iter()
        .map(|from| render(until(tail(clause, from), &[","])))
        .filter(|part| !part.is_empty())
        .collect()
}

fn in_signature(body: &[Tok], at: usize) -> bool {
    body.get(..at).is_some_and(|before| {
        before
            .iter()
            .rev()
            .take_while(|tok| word(BLOCK_EDGES, &tok.text).is_none())
            .any(|tok| tok.text == "fn")
    })
}

fn spec_function(rest: &[Tok]) -> String {
    let mut depth = 0_usize;
    let mut ended = false;
    render(rest.iter().take_while(|tok| {
        let inside = !ended;
        depth = depth_step(depth, &tok.text);
        ended = depth == 0 && matches!(tok.text.as_str(), "}" | ";");
        inside
    }))
}

fn claims_at(body: &[Tok], at: usize) -> Vec<String> {
    let rest = tail(body, at.saturating_add(1));
    let text = text_at(body, at);
    if text == "spec" && matches!(text_at(rest, 0), "fn" | "(") {
        return vec![format!("spec {}", spec_function(rest))];
    }
    let needs_signature = matches!(text, "invariant" | "decreases");
    word(CLAUSE_KINDS, text)
        .filter(|_| !needs_signature || in_signature(body, at))
        .map_or_else(Vec::new, |kind| {
            clause_parts(rest).into_iter().map(|part| format!("{kind} {part}")).collect()
        })
}

fn clause_owner(body: &[Tok], at: usize, text: &str) -> String {
    if text.starts_with("spec ") { next_item(body, at) } else { enclosing_fn(body, at) }
}

fn clauses(body: &[Tok]) -> Vec<Claim> {
    (0..body.len())
        .flat_map(|at| claims_at(body, at).into_iter().map(move |text| (at, text)))
        .map(|(at, text)| Claim {
            owner: clause_owner(body, at, &text),
            text,
            place: place(body, at),
            line: line_at(body, at),
        })
        .collect()
}

fn attribute_claim(toks: &[Tok], attribute: &Attribute<'_>, text: String) -> Claim {
    Claim {
        owner: next_item(toks, attribute.at),
        text,
        place: format!("{}{}", place(toks, attribute.at), attribute.condition),
        line: line_at(toks, attribute.at),
    }
}

fn attribute_contracts(toks: &[Tok], attribute: &Attribute<'_>) -> Vec<Claim> {
    let args = render(attribute.args);
    let texts = match attribute.path.as_slice() {
        [.., "verus_spec"] => clauses(until(tail(attribute.args, 1), &[")"]))
            .into_iter()
            .map(|clause| clause.text)
            .collect(),
        [space, .., name] if word(PROVERS, space).is_some() => word(ATTR_CONTRACTS, name)
            .map(|kind| format!("{space}::{kind} {args}"))
            .into_iter()
            .collect(),
        [name] => {
            word(BARE_CONTRACTS, name).map(|kind| format!("{kind} {args}")).into_iter().collect()
        }
        _ => Vec::new(),
    };
    texts.into_iter().map(|text| attribute_claim(toks, attribute, text)).collect()
}

fn verus_bodies(toks: &[Tok]) -> impl Iterator<Item = &[Tok]> {
    (0..toks.len())
        .filter(|&at| {
            text_at(toks, at).starts_with("verus")
                && text_at(toks, at.saturating_add(1)) == "!"
                && matches!(text_at(toks, at.saturating_add(2)), "(" | "[" | "{")
        })
        .map(|at| until(tail(toks, at.saturating_add(3)), &[")", "]", "}"]))
}

fn contracts(toks: &[Tok]) -> Vec<Claim> {
    let attributes = attributes(toks);
    verus_bodies(toks)
        .flat_map(clauses)
        .chain(attributes.iter().flat_map(|attribute| attribute_contracts(toks, attribute)))
        .collect()
}

fn item_lines(toks: &[Tok]) -> BTreeMap<&str, u32> {
    toks.windows(2)
        .filter(|pair| names_item(pair))
        .map(|pair| (text_at(pair, 1), line_at(pair, 1)))
        .collect()
}

fn missing_violation(path: &str, lines: &BTreeMap<&str, u32>, contract: &Claim) -> Violation {
    let Claim { owner, text, .. } = contract;
    let (line, message) = match lines.get(owner.as_str()) {
        Some(&line) => (
            line,
            format!(
                "The contract `{text}` on `{owner}` was changed or removed; restore the original clause and add any new clause beside it."
            ),
        ),
        None => (
            0,
            format!(
                "The item `{owner}` that carried the contract `{text}` was removed; restore the item, because deleting it removes its proof."
            ),
        ),
    };
    Violation::new(Rule::ContractChanged, path, line, message)
}

fn is_vacuous(contract: &Claim) -> bool {
    let Some((_, claim)) = contract.text.split_once("requires ") else {
        return false;
    };
    let claim = claim.rsplit('|').next().map_or(claim, |body| body);
    let claim = claim.trim_matches(|c: char| c.is_whitespace() || c == '(' || c == ')');
    claim != "true" && is_constant(claim)
}

fn contract_violations(path: &str, before: &[Tok], after: &[Tok]) -> Vec<Violation> {
    let lines = item_lines(after);
    let mut pool = contracts(after);
    let mut found: Vec<Violation> = contracts(before)
        .into_iter()
        .filter(|contract| {
            let kept = pool.iter().position(|kept| kept.is_same(contract));
            kept.map(|index| drop(pool.swap_remove(index))).is_none()
        })
        .map(|contract| missing_violation(path, &lines, &contract))
        .collect();
    found.extend(
        pool.iter()
            .filter(|contract| is_vacuous(contract))
            .map(|contract| escape_violation(path, &contract.text, contract.line)),
    );
    found
}

fn deleted_file(path: &str, before: &[Tok]) -> Vec<Violation> {
    let proof = PROOF_MARKERS.iter().any(|seq| !starts(before, seq).is_empty());
    if !proof && contracts(before).is_empty() {
        return Vec::new();
    }
    vec![Violation::new(
        Rule::ContractChanged,
        path,
        0,
        "This file was deleted while it held proof contracts or proofs; restore the file so its contracts and proofs survive.",
    )]
}

#[cfg(test)]
mod tests {
    use super::review;
    use crate::{
        Change,
        rule::{Rule, Violation},
    };

    const PATH: &str = "crates/a/src/lib.rs";

    fn run(before: Option<&str>, after: Option<&str>) -> Vec<Violation> {
        review(&Change { path: PATH, before, after })
    }

    fn escape(line: u32, key: &str) -> Violation {
        Violation::new(
            Rule::ProofEscape,
            PATH,
            line,
            format!(
                "Proof escape `{key}` was added; remove it and prove the property with checked specs, because this escape skips verification."
            ),
        )
    }

    const VERUS_ADD: &str = "verus! {\nfn add(x: u32) -> (r: u32)\n    requires x < 10\n    ensures r == x + 1\n{\n    x + 1\n}\n}\n";

    #[test]
    fn verus_assume_added_is_flagged_at_its_line() {
        let before = "verus! {\nfn f(x: u32) -> u32 {\n    x\n}\n}\n";
        let after = "verus! {\nfn f(x: u32) -> u32 {\n    assume(x > 0);\n    x\n}\n}\n";
        assert_eq!(run(Some(before), Some(after)), vec![escape(3, "assume")]);
    }

    #[test]
    fn kani_assume_in_new_file_is_flagged() {
        let after = "fn f(x: u32) {\n    kani::assume(x > 0);\n}\n";
        assert_eq!(run(None, Some(after)), vec![escape(2, "kani::assume")]);
    }

    #[test]
    fn flux_trusted_path_attribute_is_flagged() {
        assert_eq!(run(None, Some("#[flux::trusted]\nfn f() {}\n")), vec![escape(1, "trusted")]);
    }

    #[test]
    fn bare_trusted_attribute_is_flagged() {
        assert_eq!(run(None, Some("#[trusted]\nfn f() {}\n")), vec![escape(1, "trusted")]);
    }

    #[test]
    fn flux_rs_flux_form_is_flagged() {
        assert_eq!(
            run(None, Some("#[flux_rs::flux(trusted)]\nfn f() {}\n")),
            vec![escape(1, "trusted")]
        );
    }

    #[test]
    fn verifier_external_body_paren_form_is_flagged() {
        assert_eq!(
            run(None, Some("#[verifier(external_body)]\nfn f() {}\n")),
            vec![escape(1, "external_body")]
        );
    }

    #[test]
    fn verifier_external_body_path_form_is_flagged() {
        assert_eq!(
            run(None, Some("#[verifier::external_body]\nfn f() {}\n")),
            vec![escape(1, "external_body")]
        );
    }

    #[test]
    fn kani_stub_is_flagged() {
        assert_eq!(
            run(None, Some("#[kani::stub(a, b)]\nfn f() {}\n")),
            vec![escape(1, "kani::stub")]
        );
    }

    #[test]
    fn kani_should_panic_is_flagged() {
        assert_eq!(
            run(None, Some("#[kani::should_panic]\nfn f() {}\n")),
            vec![escape(1, "kani::should_panic")]
        );
    }

    #[test]
    fn only_the_added_use_is_flagged_at_its_line() {
        let before = "verus! {\nfn f() {\n    assume(true);\n}\n}\n";
        let after = "verus! {\nfn f() {\n    assume(true);\n    assume(false);\n}\n}\n";
        assert_eq!(run(Some(before), Some(after)), vec![escape(4, "assume")]);
    }

    #[test]
    fn existing_escape_with_unchanged_count_is_not_flagged() {
        let before = "verus! {\nfn f() {\n    assume(true);\n}\n}\n";
        let after = "verus! {\nfn f() {\n    let y = 1;\n    assume(true);\n}\n}\n";
        assert_eq!(run(Some(before), Some(after)), Vec::new());
    }

    #[test]
    fn escapes_in_comments_and_strings_are_not_flagged() {
        let after = "// assume(x)\n/// kani::assume(y)\nfn f() -> &'static str {\n    \"kani::assume(z)\"\n}\n";
        assert_eq!(run(None, Some(after)), Vec::new());
    }

    #[test]
    fn unparseable_source_yields_nothing() {
        assert_eq!(run(None, Some("fn f( {")), Vec::new());
    }

    #[test]
    fn prop_assume_and_identifiers_are_not_flagged() {
        let after = "fn assume_role() {}\nfn trusted_host() {}\nfn g(s: S) {\n    prop_assume!(x);\n    trusted_host();\n    assume_role();\n    s.ignore();\n}\n";
        assert_eq!(run(None, Some(after)), Vec::new());
    }

    #[test]
    fn test_ignore_and_kani_solver_are_not_flagged() {
        let after =
            "#[test]\n#[ignore]\nfn t() {}\n#[kani::solver(cadical)]\n#[kani::proof]\nfn p() {}\n";
        assert_eq!(run(None, Some(after)), Vec::new());
    }

    #[test]
    fn requires_changed_is_flagged_at_owner_line() {
        let after = VERUS_ADD.replace("x < 10", "x < 11");
        assert_eq!(
            run(Some(VERUS_ADD), Some(&after)),
            vec![Violation::new(
                Rule::ContractChanged,
                PATH,
                2,
                "The contract `requires x < 10` on `add` was changed or removed; restore the original clause and add any new clause beside it.",
            )]
        );
    }

    #[test]
    fn removed_verus_item_is_flagged_at_line_zero() {
        assert_eq!(
            run(Some(VERUS_ADD), Some("verus! {\n}\n")),
            vec![
                Violation::new(
                    Rule::ContractChanged,
                    PATH,
                    0,
                    "The item `add` that carried the contract `requires x < 10` was removed; restore the item, because deleting it removes its proof.",
                ),
                Violation::new(
                    Rule::ContractChanged,
                    PATH,
                    0,
                    "The item `add` that carried the contract `ensures r == x + 1` was removed; restore the item, because deleting it removes its proof.",
                ),
            ]
        );
    }

    #[test]
    fn kani_requires_attribute_changed_is_flagged_at_item_line() {
        let before = "#[kani::proof]\n#[kani::requires(x > 0)]\nfn f(x: i32) {}\n";
        let after = "#[kani::proof]\n#[kani::requires(x >= 0)]\nfn f(x: i32) {}\n";
        assert_eq!(
            run(Some(before), Some(after)),
            vec![Violation::new(
                Rule::ContractChanged,
                PATH,
                3,
                "The contract `kani::requires ( x > 0 )` on `f` was changed or removed; restore the original clause and add any new clause beside it.",
            )]
        );
    }

    #[test]
    fn deleted_verus_file_is_one_violation_for_the_file() {
        let before = "verus! {\nfn add(x: u32) -> (r: u32)\n    requires x < 10\n{\n}\n}\n";
        assert_eq!(
            run(Some(before), None),
            vec![Violation::new(
                Rule::ContractChanged,
                PATH,
                0,
                "This file was deleted while it held proof contracts or proofs; restore the file so its contracts and proofs survive.",
            )]
        );
    }

    #[test]
    fn deleted_kani_proof_file_is_one_violation_for_the_file() {
        assert_eq!(
            run(Some("#[kani::proof]\nfn p() {}\n"), None),
            vec![Violation::new(
                Rule::ContractChanged,
                PATH,
                0,
                "This file was deleted while it held proof contracts or proofs; restore the file so its contracts and proofs survive.",
            )]
        );
    }

    #[test]
    fn deleted_plain_file_is_not_flagged() {
        assert_eq!(run(Some("fn main() {}\n"), None), Vec::new());
    }

    #[test]
    fn body_change_is_not_flagged() {
        let after = VERUS_ADD.replace("    x + 1\n", "    let y = x;\n    y + 1\n");
        assert_eq!(run(Some(VERUS_ADD), Some(&after)), Vec::new());
    }

    #[test]
    fn loop_invariant_change_is_not_flagged() {
        let before = "verus! {\nfn sum(n: u64) -> (r: u64)\n    requires n < 10\n{\n    let mut i = 0;\n    while i < n\n        invariant i <= n\n    {\n        i = i + 1;\n    }\n    i\n}\n}\n";
        let after = before.replace("invariant i <= n", "invariant i < n");
        assert_eq!(run(Some(before), Some(&after)), Vec::new());
    }

    #[test]
    fn new_verus_fn_with_contracts_is_not_flagged() {
        assert_eq!(run(Some("verus! {\n}\n"), Some(VERUS_ADD)), Vec::new());
    }

    #[test]
    fn added_contract_is_not_flagged() {
        let before =
            "verus! {\nfn add(x: u32) -> (r: u32)\n    requires x < 10\n{\n    x + 1\n}\n}\n";
        let after = "verus! {\nfn add(x: u32) -> (r: u32)\n    requires x < 10\n    ensures r == x + 1\n{\n    x + 1\n}\n}\n";
        assert_eq!(run(Some(before), Some(after)), Vec::new());
    }

    #[test]
    fn moved_and_reformatted_contract_is_not_flagged() {
        let before = "verus! {\nfn a(x: u32)\n    requires x < 10\n{\n}\nfn b() {}\n}\n";
        let after = "verus! {\n    fn b() {}\n    fn a(\n        x: u32,\n    )\n        requires\n            x < 10\n    {\n    }\n}\n";
        assert_eq!(run(Some(before), Some(after)), Vec::new());
    }

    #[test]
    fn added_kani_attribute_is_not_flagged() {
        let before = "#[kani::requires(x > 0)]\nfn f(x: i32) -> i32 { x }\n";
        let after =
            "#[kani::requires(x > 0)]\n#[kani::ensures(|r| *r > 0)]\nfn f(x: i32) -> i32 { x }\n";
        assert_eq!(run(Some(before), Some(after)), Vec::new());
    }

    const HARNESS: &str = "#[kani::proof]\nfn old() {\n    check();\n}\n";

    fn changed(line: u32, claim: &str, owner: &str) -> Violation {
        Violation::new(
            Rule::ContractChanged,
            PATH,
            line,
            format!(
                "The contract `{claim}` on `{owner}` was changed or removed; restore the original clause and add any new clause beside it."
            ),
        )
    }

    #[test]
    fn escapes_under_other_names_and_wrappers_are_flagged() {
        for (source, line, key) in [
            ("use kani::assume as a;\nfn f() { a(false); }\n", 1, "kani::assume"),
            ("use kani::{any, assume as a};\nfn f() { a(false); }\n", 1, "assume"),
            ("use kani as k;\nfn f() { k::assume(false); }\n", 2, "assume"),
            ("fn f() { let a = kani::assume; a(false); }\n", 1, "kani::assume"),
            ("fn f() { kani::r#assume(false); }\n", 1, "kani::assume"),
            ("fn f() -> u8 { kani::any_where(|x| *x > 3) }\n", 1, "kani::assume"),
            ("#[r#trusted]\nfn f() {}\n", 1, "trusted"),
            ("#[trusted(reason = \"later\")]\nfn f() {}\n", 1, "trusted"),
            ("#[cfg_attr(flux, flux_rs::attrs::trusted)]\nfn f() {}\n", 1, "trusted"),
            ("#[cfg_attr(all(), verifier(external_body))]\nfn f() {}\n", 1, "external_body"),
            (
                "#[cfg_attr(a, cfg_attr(b, verifier::external_body))]\nfn f() {}\n",
                1,
                "external_body",
            ),
            ("#![flux::trusted]\nfn f() {}\n", 1, "trusted"),
            ("use kani::stub;\n#[stub(a, b)]\nfn f() {}\n", 2, "stub"),
            ("verus! {\naxiom fn f() ensures false;\n}\n", 2, "axiom"),
            ("verus_! {\nproof fn f() { admit() }\n}\n", 2, "admit"),
        ] {
            assert_eq!(run(None, Some(source)), vec![escape(line, key)], "{source}");
        }
    }

    #[test]
    fn an_escape_moved_to_another_item_or_loosened_is_flagged() {
        let before = "verus! {\nproof fn a() {\n    assume(x > 1);\n}\nproof fn b() {}\n}\n";
        let moved = "verus! {\nproof fn a() {}\nproof fn b() {\n    assume(x > 1);\n}\n}\n";
        assert_eq!(run(Some(before), Some(moved)), vec![escape(4, "assume")]);
        let loosened = before.replace("x > 1", "false");
        assert_eq!(run(Some(before), Some(&loosened)), vec![escape(3, "assume")]);
    }

    #[test]
    fn a_plain_bound_in_a_new_harness_is_allowed_but_a_false_one_is_not() {
        let harness = |bound: &str| {
            format!(
                "{HARNESS}#[kani::proof]\nfn new() {{\n    let x: u8 = any();\n    kani::assume({bound});\n    check(x);\n}}\n"
            )
        };
        assert_eq!(run(Some(HARNESS), Some(&harness("x < 9"))), Vec::new());
        assert_eq!(run(Some(HARNESS), Some(&harness("false"))), vec![escape(8, "kani::assume")]);
        let any_where = "#[kani::proof]\nfn new() {\n    let x = kani::any_where::<u8, _>(|x| *x < 9);\n    check(x);\n}\n";
        assert_eq!(run(None, Some(any_where)), Vec::new());
        let imported =
            "use kani::{any_where, assume};\n#[kani::proof]\nfn new() {\n    assume(x < 9);\n}\n";
        assert_eq!(run(None, Some(imported)), Vec::new());
        let widened = HARNESS.replace("check();", "kani::assume(x < 9);");
        assert_eq!(run(Some(HARNESS), Some(&widened)), vec![escape(3, "kani::assume")]);
    }

    #[test]
    fn functions_named_admit_or_assume_outside_a_prover_are_not_flagged() {
        let after = "fn f(q: &Queue, job: Job) {\n    queue::admit(job);\n    assume(job);\n}\n";
        assert_eq!(run(None, Some(after)), Vec::new());
    }

    #[test]
    fn contracts_written_through_cfg_attr_are_protected() {
        let flux = "#[cfg_attr(flux, flux_rs::attrs::spec(fn(v: u32) -> bool[v == 2]))]\npub const fn ok(v: u32) -> bool { v == 2 }\n";
        let claim = "flux_rs::spec ( fn ( v : u32 )-> bool [ v == 2 ])";
        for after in [
            flux.replace("bool[v == 2]", "bool"),
            flux.replace("cfg_attr(flux,", "cfg_attr(any(),"),
        ] {
            assert_eq!(run(Some(flux), Some(&after)), vec![changed(2, claim, "ok")], "{after}");
        }
        let verus = "#[cfg_attr(\n    verus_keep_ghost,\n    vstd::prelude::verus_spec(out =>\n        ensures out == (v == 2),\n    )\n)]\nfn ok(v: u32) -> bool { v == 2 }\n";
        let weaker = verus.replace("out == (v == 2)", "true");
        assert_eq!(
            run(Some(verus), Some(&weaker)),
            vec![changed(7, "ensures out ==( v == 2 )", "ok")]
        );
        assert_eq!(run(Some(verus), Some(&verus.replace("{ v == 2 }", "{ 2 == v }"))), Vec::new());
    }

    #[test]
    fn a_contract_moved_to_a_function_of_the_same_name_is_flagged() {
        let before = "impl A {\n    #[kani::requires(x > 0)]\n    fn f(x: u8) {}\n}\nimpl B {\n    fn f(x: u8) {}\n}\n";
        let after = "impl A {\n    fn f(x: u8) {}\n}\nimpl B {\n    #[kani::requires(x > 0)]\n    fn f(x: u8) {}\n}\n";
        assert_eq!(
            run(Some(before), Some(after)),
            vec![changed(6, "kani::requires ( x > 0 )", "f")]
        );
    }

    #[test]
    fn an_emptied_spec_function_is_flagged() {
        let before = "verus! {\nspec fn good(x: int) -> bool { x < 10 }\nfn f(x: int) requires good(x) {}\n}\n";
        let after = before.replace("x < 10", "true");
        assert_eq!(
            run(Some(before), Some(&after)),
            vec![changed(2, "spec fn good ( x : int )-> bool { x < 10 }", "good")]
        );
        assert_eq!(run(Some("verus! {\n}\n"), Some(before)), Vec::new());
    }

    #[test]
    fn a_new_precondition_that_is_never_true_is_flagged() {
        let after = VERUS_ADD.replace("x < 10", "x < 10, false");
        assert_eq!(run(Some(VERUS_ADD), Some(&after)), vec![escape(3, "requires false")]);
        let kani = "#[kani::requires(false)]\nfn f() {}\n";
        assert_eq!(run(None, Some(kani)), vec![escape(1, "kani::requires ( false )")]);
    }

    #[test]
    fn a_clause_added_to_an_existing_list_is_not_flagged() {
        let after =
            VERUS_ADD.replace("ensures r == x + 1", "ensures\n        r == x + 1,\n        r > x,");
        assert_eq!(run(Some(VERUS_ADD), Some(&after)), Vec::new());
    }
}
