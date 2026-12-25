use crate::{
    Change,
    rule::{Rule, Violation},
    source::{is_rust, line_of},
};
use proc_macro2::{Delimiter, Group, TokenStream, TokenTree};
use std::collections::{BTreeMap, BTreeSet};

type Call = (&'static str, &'static [&'static str]);
type Frame = (proc_macro2::token_stream::IntoIter, Option<Tok>);
type Hit = (String, u32);
type Contract = (String, String);

const VERUS_ATTRS: &str = "external_body external external_fn_specification external_type_specification truncate exec_allows_no_decreases_clause assume_termination loop_isolation";
const BARE_ATTRS: &str =
    "external_body external external_fn_specification external_type_specification trusted";
const FLUX_ATTRS: &str = "trusted trusted_impl ignore should_fail extern_spec";
const KANI_ATTRS: &str = "stub stub_verified should_panic";
const CLAUSE_KINDS: &str = "requires ensures recommends invariant decreases";
const ATTR_CONTRACTS: &str = "requires ensures modifies unwind proof_for_contract sig spec refined_by invariant field variant";
const ITEM_KEYWORDS: &str = "fn struct enum union trait mod static type";
const BLOCK_EDGES: &str = "; { }";
const CLOSERS: &str = "{ ; ) ] }";
const CALLS: &[Call] = &[
    ("assume", &["assume", "("]),
    ("admit", &["admit", "("]),
    ("assume_specification", &["assume_specification"]),
];
const PROOF_MARKERS: &[&[&str]] =
    &[&["kani", ":", ":", "proof"], &["proof", "fn"], &["verus", "!"]];

struct Tok {
    text: String,
    line: u32,
}

fn word(list: &'static str, text: &str) -> Option<&'static str> {
    list.split(' ').find(|known| *known == text)
}
const fn separator(first_or_glued: bool) -> &'static str {
    if first_or_glued { "" } else { " " }
}

fn render<'a>(toks: impl Iterator<Item = &'a Tok>) -> String {
    toks.fold((String::new(), false), |(mut acc, prev), tok| {
        let punct = tok.text.chars().all(|c| c.is_ascii_punctuation());
        acc.push_str(separator(acc.is_empty() || (prev && punct)));
        acc.push_str(&tok.text);
        (acc, punct)
    })
    .0
}

#[must_use]
pub fn review(change: &Change<'_>) -> Vec<Violation> {
    if !is_rust(change.path) {
        return Vec::new();
    }
    let Some(before) = change.before.map_or_else(|| Some(Vec::new()), tokenize) else {
        return Vec::new();
    };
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

fn tokenize(text: &str) -> Option<Vec<Tok>> {
    text.parse::<TokenStream>().map(flatten).ok()
}

fn flatten(stream: TokenStream) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut stack: Vec<Frame> = vec![(stream.into_iter(), None)];
    while let Some((iter, _)) = stack.last_mut() {
        match iter.next() {
            Some(TokenTree::Group(group)) => enter(&mut stack, &mut out, &group),
            Some(tree) => out.push(Tok { text: tree.to_string(), line: line_of(tree.span()) }),
            None => out.extend(stack.pop().and_then(|(_, close)| close)),
        }
    }
    out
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

fn tail(toks: &[Tok], from: usize) -> &[Tok] {
    toks.get(from..).map_or(&[][..], |rest| rest)
}

fn depth_step(depth: usize, text: &str) -> usize {
    match text {
        "(" | "[" | "{" => depth.saturating_add(1),
        ")" | "]" | "}" => depth.saturating_sub(1),
        _ => depth,
    }
}

fn bracket_body<'a>(rest: &'a [Tok], close: &str) -> &'a [Tok] {
    let mut depth = 0_usize;
    let end = rest.iter().position(|tok| {
        let ends = tok.text == close && depth == 0;
        depth = depth_step(depth, &tok.text);
        ends
    });
    end.and_then(|end| rest.get(..end)).map_or(rest, |front| front)
}

fn starts(toks: &[Tok], seq: &[&str]) -> Vec<usize> {
    (0..toks.len())
        .filter(|&at| {
            let rest = tail(toks, at);
            rest.len() >= seq.len() && rest.iter().zip(seq).all(|(tok, want)| tok.text == *want)
        })
        .collect()
}

fn hits(toks: &[Tok], key: &str, indices: Vec<usize>) -> Vec<Hit> {
    indices
        .into_iter()
        .map(|at| (key.to_owned(), tail(toks, at).first().map_or(0, |tok| tok.line)))
        .collect()
}

fn is_free_call(toks: &[Tok], at: usize) -> bool {
    let preceding: Vec<&str> = toks.get(..at).map_or_else(Vec::new, |before| {
        before.iter().rev().take(3).map(|tok| tok.text.as_str()).collect()
    });
    !matches!(preceding.as_slice(), ["." | "fn", ..] | [":", ":", "kani", ..])
}

fn call_hits(toks: &[Tok], key: &str, seq: &[&str]) -> Vec<Hit> {
    let free = starts(toks, seq).into_iter().filter(|&at| is_free_call(toks, at)).collect();
    hits(toks, key, free)
}

fn attribute_keys(texts: &[&str]) -> Vec<&'static str> {
    let words = |args: &[&str], list| args.iter().filter_map(|arg| word(list, arg)).collect();
    match texts {
        [name] => word(BARE_ATTRS, name).into_iter().collect(),
        ["flux_rs", ":", ":", "flux", "(", args @ ..] => words(args, FLUX_ATTRS),
        [ns, ":", ":", name, ..] if matches!(*ns, "flux" | "flux_rs") => {
            word(FLUX_ATTRS, name).into_iter().collect()
        }
        ["verifier", "(", args @ ..] => words(args, VERUS_ATTRS),
        _ => Vec::new(),
    }
}

fn attribute_hits_at(toks: &[Tok], at: usize) -> Vec<Hit> {
    let inner = bracket_body(tail(toks, at.saturating_add(2)), "]");
    let texts: Vec<&str> = inner.iter().map(|tok| tok.text.as_str()).collect();
    let line = tail(toks, at).first().map_or(0, |tok| tok.line);
    attribute_keys(&texts).into_iter().map(|key| (key.to_owned(), line)).collect()
}

fn escape_hits(toks: &[Tok]) -> Vec<Hit> {
    let calls = CALLS.iter().flat_map(|&(key, seq)| call_hits(toks, key, seq));
    let kani = hits(toks, "kani::assume", starts(toks, &["kani", ":", ":", "assume", "("]));
    let kani_attrs = KANI_ATTRS.split(' ').flat_map(|name| {
        hits(toks, &format!("kani::{name}"), starts(toks, &["kani", ":", ":", name]))
    });
    let verifier = VERUS_ATTRS
        .split(' ')
        .flat_map(|name| hits(toks, name, starts(toks, &["verifier", ":", ":", name])));
    let attributes =
        starts(toks, &["#", "["]).into_iter().flat_map(|at| attribute_hits_at(toks, at));
    let mut found: Vec<Hit> =
        calls.chain(kani).chain(kani_attrs).chain(verifier).chain(attributes).collect();
    found.sort_by_key(|hit| hit.1);
    found
}

fn escape_violations(path: &str, before: &[Tok], after: &[Tok]) -> Vec<Violation> {
    let (before_hits, after_hits) = (escape_hits(before), escape_hits(after));
    let keys: BTreeSet<String> = after_hits.iter().map(|hit| hit.0.clone()).collect();
    keys.iter().flat_map(|key| added_escapes(path, key, &before_hits, &after_hits)).collect()
}

fn added_escapes(path: &str, key: &str, before: &[Hit], after: &[Hit]) -> Vec<Violation> {
    let lines: Vec<u32> = after.iter().filter(|hit| hit.0 == key).map(|hit| hit.1).collect();
    let before_count = before.iter().filter(|hit| hit.0 == key).count();
    let skip = lines.len().min(before_count);
    lines.into_iter().skip(skip).map(|line| escape_violation(path, key, line)).collect()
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

fn clause_text(rest: &[Tok]) -> String {
    let mut depth = 0_usize;
    render(rest.iter().take_while(|tok| {
        let ends = depth == 0
            && (word(CLAUSE_KINDS, &tok.text).is_some() || word(CLOSERS, &tok.text).is_some());
        depth = depth_step(depth, &tok.text);
        !ends
    }))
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

fn clause_at(body: &[Tok], at: usize, owner: &str) -> Option<Contract> {
    let kind = word(CLAUSE_KINDS, &tail(body, at).first()?.text)?;
    let needs_signature = kind == "invariant" || kind == "decreases";
    (!needs_signature || in_signature(body, at)).then(|| {
        (owner.to_owned(), format!("{kind} {}", clause_text(tail(body, at.saturating_add(1)))))
    })
}

fn name_after(body: &[Tok], at: usize) -> String {
    tail(body, at.saturating_add(1)).first().map_or_else(String::new, |name| name.text.clone())
}

fn next_owner(body: &[Tok], at: usize, owner: String) -> String {
    match tail(body, at).first() {
        Some(tok) if tok.text == "fn" => name_after(body, at),
        _ => owner,
    }
}

fn clauses(body: &[Tok]) -> Vec<Contract> {
    let mut owner = String::new();
    let mut found = Vec::new();
    for (at, _) in body.iter().enumerate() {
        owner = next_owner(body, at, owner);
        found.extend(clause_at(body, at, &owner));
    }
    found
}

fn item_names(toks: &[Tok]) -> Vec<(String, u32)> {
    toks.windows(2)
        .filter_map(|pair| match pair {
            [keyword, name] if word(ITEM_KEYWORDS, &keyword.text).is_some() => {
                Some((name.text.clone(), name.line))
            }
            _ => None,
        })
        .collect()
}

fn attribute_contract(toks: &[Tok], at: usize) -> Option<Contract> {
    let inner = bracket_body(tail(toks, at.saturating_add(2)), "]");
    match inner {
        [ns, c1, c2, name, ..]
            if c1.text == ":"
                && c2.text == ":"
                && matches!(ns.text.as_str(), "kani" | "flux" | "flux_rs") =>
        {
            let kind = word(ATTR_CONTRACTS, &name.text)?;
            let owner = item_names(tail(toks, at))
                .into_iter()
                .next()
                .map_or_else(String::new, |(item, _)| item);
            Some((owner, format!("{}::{kind} {}", ns.text, render(tail(inner, 4).iter()))))
        }
        _ => None,
    }
}

fn contracts(toks: &[Tok]) -> Vec<Contract> {
    let mut found: Vec<Contract> = starts(toks, &["verus", "!", "{"])
        .into_iter()
        .flat_map(|at| clauses(bracket_body(tail(toks, at.saturating_add(3)), "}")))
        .collect();
    found.extend(
        starts(toks, &["#", "["]).into_iter().filter_map(|at| attribute_contract(toks, at)),
    );
    found
}

fn missing_violation(path: &str, owners: &BTreeMap<String, u32>, contract: &Contract) -> Violation {
    let (owner, claim) = (&contract.0, &contract.1);
    let (line, message) = match owners.get(owner) {
        Some(&line) => (
            line,
            format!(
                "The contract `{claim}` on `{owner}` was changed or removed; restore the original clause and add any new clause beside it."
            ),
        ),
        None => (
            0,
            format!(
                "The item `{owner}` that carried the contract `{claim}` was removed; restore the item, because deleting it removes its proof."
            ),
        ),
    };
    Violation::new(Rule::ContractChanged, path, line, message)
}

fn contract_violations(path: &str, before: &[Tok], after: &[Tok]) -> Vec<Violation> {
    let owners: BTreeMap<String, u32> = item_names(after).into_iter().collect();
    let mut pool = contracts(after);
    contracts(before)
        .into_iter()
        .filter(|contract| {
            let found = pool.iter().position(|kept| kept == contract);
            found.map(|index| drop(pool.swap_remove(index))).is_none()
        })
        .map(|contract| missing_violation(path, &owners, &contract))
        .collect()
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
}
