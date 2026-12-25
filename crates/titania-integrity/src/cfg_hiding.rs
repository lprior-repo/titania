use crate::{
    Change, Rule, Violation,
    source::is_rust,
    token_walk::{
        Level, Meta, Place, attributes, ident, is_brace, is_comma, is_ident, is_production_file,
        is_punct, levels, line, ordered, split_commas, tails,
    },
};
use proc_macro2::{Delimiter, TokenStream, TokenTree};
use quote::{ToTokens, quote};
use syn::{Expr, Lit, MetaList, ext::IdentExt};

type Split<'a> = (&'a [TokenTree], &'a [TokenTree]);

const MAX_ATOMS: usize = 10;
const SHIPPED_OFF: &[&str] = &[
    "clippy",
    "dylint_lib",
    "test",
    "doc",
    "doctest",
    "miri",
    "kani",
    "flux",
    "loom",
    "verus_keep_ghost",
    "fuzzing",
    "docsrs",
    "rust_analyzer",
];
const CONFIGURING_ATTRIBUTES: &[&str] = &["allow", "expect", "warn", "cfg", "path", "ignore"];
const SELECT_MACROS: &[&str] = &["cfg_select", "cfg_match"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Config {
    Ship,
    Lint,
    Test,
}

#[derive(Clone, PartialEq, Eq)]
enum Atom {
    Constant(bool),
    Flag(String),
    Value(String, String),
}

enum Node {
    Leaf(Atom),
    Not(usize),
    All(Vec<usize>),
    Any(Vec<usize>),
}

enum Shape {
    Leaf(Atom),
    Not(TokenStream),
    All(Vec<TokenStream>),
    Any(Vec<TokenStream>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Site {
    Gate,
    Expression,
    Conditional { listed: bool },
}

struct Found {
    line: u32,
    text: String,
    site: Site,
    nodes: Option<Vec<Node>>,
}

struct Arm {
    line: u32,
    first: bool,
    predicate: Option<TokenStream>,
}

#[must_use]
pub fn review(change: &Change<'_>) -> Vec<Violation> {
    let checked = is_rust(change.path) && is_production_file(change.path);
    let found = change.after.filter(|_| checked).and_then(levels).map_or_else(Vec::new, |levels| {
        levels.iter().filter(|level| !level.test).flat_map(level_findings).collect()
    });
    let violation = |found: &Found| {
        judge(found).map(|(rule, message)| Violation::new(rule, change.path, found.line, message))
    };
    ordered(found.iter().filter_map(violation).collect())
}

fn level_findings(level: &Level) -> Vec<Found> {
    let trees = level.trees.as_slice();
    let in_macro = level.place == Place::Macro;
    let mut out = attributes(trees)
        .into_iter()
        .flat_map(|written| conditional_findings(written.line, &written.meta))
        .chain(tails(trees).flat_map(|tail| tail_findings(tail, in_macro)))
        .collect::<Vec<_>>();
    if SELECT_MACROS.contains(&level.macro_name.as_str()) {
        out.extend(effective_arms(select_arms(trees)));
    } else if in_macro {
        out.extend(effective_arms(if_arms(trees)));
    }
    out
}

fn tail_findings(tail: &[TokenTree], in_macro: bool) -> Vec<Found> {
    match tail {
        [name, bang, TokenTree::Group(group), ..]
            if is_ident(name, "cfg") && is_punct(bang, '!') =>
        {
            vec![found(line(name), group.stream(), Site::Expression)]
        }
        [name @ TokenTree::Ident(_), TokenTree::Group(group), ..]
            if in_macro && group.delimiter() == Delimiter::Parenthesis =>
        {
            conditional_findings(line(name), &Meta::read(quote!(#name #group)))
        }
        _ => Vec::new(),
    }
}

fn conditional_findings(line: u32, meta: &Meta) -> Vec<Found> {
    match meta.name.as_str() {
        _ if meta.args.is_empty() => Vec::new(),
        "cfg" => vec![found(line, meta.args.clone(), Site::Gate)],
        "cfg_attr" => cfg_attr_findings(line, meta.args.clone()),
        _ => Vec::new(),
    }
}

fn cfg_attr_findings(line: u32, args: TokenStream) -> Vec<Found> {
    let mut parts = split_commas(args).into_iter();
    let Some(predicate) = parts.next() else {
        return Vec::new();
    };
    let attributes = parts.map(Meta::read).collect::<Vec<_>>();
    let listed = attributes.iter().any(|meta| CONFIGURING_ATTRIBUTES.contains(&meta.name.as_str()));
    let mut out = vec![found(line, predicate.clone(), Site::Conditional { listed })];
    out.extend(attributes.iter().filter(|meta| meta.name == "cfg").map(|meta| {
        let inner = &meta.args;
        let nodes = build(quote!(all(#predicate, #inner)));
        Found { line, text: predicate.to_string(), site: Site::Gate, nodes }
    }));
    out
}

fn if_arms(trees: &[TokenTree]) -> Vec<Arm> {
    let after_else = |index: usize| {
        let before = index.checked_sub(1).and_then(|at| trees.get(at));
        before.is_some_and(|tree| is_ident(tree, "else"))
    };
    tails(trees)
        .enumerate()
        .filter_map(|(index, tail)| match tail {
            [word, hash, TokenTree::Group(attribute), ..]
                if is_ident(word, "if") && is_punct(hash, '#') =>
            {
                let meta = Meta::read(attribute.stream());
                let predicate = (meta.name == "cfg").then_some(meta.args)?;
                let first = !after_else(index);
                Some(Arm { line: line(hash), first, predicate: Some(predicate) })
            }
            [word, body, ..] if is_ident(word, "else") && is_brace(body) => {
                Some(Arm { line: line(word), first: false, predicate: None })
            }
            _ => None,
        })
        .skip_while(|arm| !arm.first)
        .collect()
}

fn select_arms(trees: &[TokenTree]) -> Vec<Arm> {
    let mut arms = Vec::new();
    let mut rest = trees;
    while let Some((predicate, body)) = next_arrow(rest) {
        arms.push(select_arm(predicate));
        rest = after_body(body);
    }
    arms
}

fn next_arrow(trees: &[TokenTree]) -> Option<Split<'_>> {
    let at = tails(trees).position(|tail| match tail {
        [eq, more, ..] => is_punct(eq, '=') && is_punct(more, '>'),
        _ => false,
    })?;
    Some((trees.get(..at)?, trees.get(at.checked_add(2)?..)?))
}

fn after_body(body: &[TokenTree]) -> &[TokenTree] {
    match body {
        [arm, comma, rest @ ..] if is_brace(arm) && is_comma(comma) => rest,
        [arm, rest @ ..] if is_brace(arm) => rest,
        _ => body.splitn(2, is_comma).nth(1).map_or(&[], |rest| rest),
    }
}

fn select_arm(predicate: &[TokenTree]) -> Arm {
    let line = predicate.first().map_or(0, line);
    let wildcard = matches!(predicate, [name] if ident(name).as_deref() == Some("_"));
    let tokens = predicate.iter().cloned().collect();
    Arm { line, first: false, predicate: (!wildcard).then_some(tokens) }
}

fn effective_arms(arms: Vec<Arm>) -> Vec<Found> {
    let start = (Vec::new(), Vec::new());
    arms.into_iter().fold(start, add_arm).0
}

fn add_arm(
    (mut found, earlier): (Vec<Found>, Vec<TokenStream>),
    arm: Arm,
) -> (Vec<Found>, Vec<TokenStream>) {
    let mut earlier = if arm.first { Vec::new() } else { earlier };
    found.push(arm_found(&arm, &earlier));
    earlier.extend(arm.predicate);
    (found, earlier)
}

fn arm_found(arm: &Arm, earlier: &[TokenStream]) -> Found {
    let tokens = arm.predicate.as_ref().map_or_else(
        || quote!(not(any(#(#earlier),*))),
        |predicate| quote!(all(#predicate, not(any(#(#earlier),*)))),
    );
    let text = arm
        .predicate
        .as_ref()
        .map_or_else(|| "every earlier arm is false".to_owned(), ToString::to_string);
    Found { line: arm.line, text, site: Site::Gate, nodes: build(tokens) }
}

fn found(line: u32, tokens: TokenStream, site: Site) -> Found {
    Found { line, text: tokens.to_string(), site, nodes: build(tokens) }
}

fn path_text(path: &syn::Path) -> String {
    path.get_ident()
        .map_or_else(|| path.to_token_stream().to_string(), |ident| ident.unraw().to_string())
}

fn value_text(expr: &Expr) -> String {
    match expr {
        Expr::Lit(syn::ExprLit { lit: Lit::Str(text), .. }) => text.value(),
        other => other.to_token_stream().to_string(),
    }
}

fn build(tokens: TokenStream) -> Option<Vec<Node>> {
    let mut nodes = vec![Node::All(Vec::new())];
    let mut pending = vec![(0_usize, tokens)];
    while let Some((slot, stream)) = pending.pop() {
        let node = attach(classify(stream)?, &mut nodes, &mut pending);
        set_node(&mut nodes, slot, node);
    }
    Some(nodes)
}

fn set_node(nodes: &mut [Node], slot: usize, node: Node) {
    if let Some(target) = nodes.get_mut(slot) {
        *target = node;
    }
}

fn set_value(values: &mut [bool], index: usize, value: bool) {
    if let Some(slot) = values.get_mut(index) {
        *slot = value;
    }
}

fn attach(shape: Shape, nodes: &mut Vec<Node>, pending: &mut Vec<(usize, TokenStream)>) -> Node {
    match shape {
        Shape::Leaf(atom) => Node::Leaf(atom),
        Shape::Not(inner) => Node::Not(defer(inner, nodes, pending)),
        Shape::All(parts) => {
            Node::All(parts.into_iter().map(|part| defer(part, nodes, pending)).collect())
        }
        Shape::Any(parts) => {
            Node::Any(parts.into_iter().map(|part| defer(part, nodes, pending)).collect())
        }
    }
}

fn defer(
    stream: TokenStream,
    nodes: &mut Vec<Node>,
    pending: &mut Vec<(usize, TokenStream)>,
) -> usize {
    let index = nodes.len();
    nodes.push(Node::All(Vec::new()));
    pending.push((index, stream));
    index
}

fn classify(stream: TokenStream) -> Option<Shape> {
    match stream.to_string().as_str() {
        "true" => Some(Shape::Leaf(Atom::Constant(true))),
        "false" => Some(Shape::Leaf(Atom::Constant(false))),
        _ => syn::parse2(stream).map_or_else(|_| None, classify_meta),
    }
}

fn classify_meta(meta: syn::Meta) -> Option<Shape> {
    match meta {
        syn::Meta::Path(path) => Some(Shape::Leaf(Atom::Flag(path_text(&path)))),
        syn::Meta::NameValue(pair) => {
            Some(Shape::Leaf(Atom::Value(path_text(&pair.path), value_text(&pair.value))))
        }
        syn::Meta::List(list) => classify_list(&list),
    }
}

fn classify_list(list: &MetaList) -> Option<Shape> {
    let parts = split_commas(list.tokens.clone());
    match path_text(&list.path).as_str() {
        "all" => Some(Shape::All(parts)),
        "any" => Some(Shape::Any(parts)),
        "not" => match <[TokenStream; 1]>::try_from(parts) {
            Ok([inner]) => Some(Shape::Not(inner)),
            Err(_) => None,
        },
        _ => Some(Shape::Leaf(Atom::Flag(list.to_token_stream().to_string()))),
    }
}

impl Atom {
    fn name(&self) -> &str {
        match self {
            Self::Constant(_) => "",
            Self::Flag(name) | Self::Value(name, _) => name.as_str(),
        }
    }

    fn key(&self) -> String {
        match self {
            Self::Constant(value) => value.to_string(),
            Self::Flag(name) => name.clone(),
            Self::Value(name, value) => format!("{name}={value}"),
        }
    }

    fn is_target(&self) -> bool {
        self.name().starts_with("target_")
            || matches!(self, Self::Flag(name) if name == "unix" || name == "windows")
    }

    fn free_in_ship(&self) -> bool {
        !matches!(self, Self::Constant(_))
            && !self.is_target()
            && !SHIPPED_OFF.contains(&self.name())
    }
}

fn default_value(atom: &Atom, config: Config) -> bool {
    match atom {
        Atom::Constant(value) => *value,
        Atom::Flag(_) | Atom::Value(..) if atom.is_target() => checked_target(atom),
        Atom::Flag(name) => flag_default(name, config),
        Atom::Value(name, value) => value_default(name, value, config),
    }
}

fn flag_default(name: &str, config: Config) -> bool {
    match name {
        "clippy" => config == Config::Lint,
        "test" => config == Config::Test,
        "debug_assertions" | "overflow_checks" => config != Config::Ship,
        _ => false,
    }
}

fn value_default(name: &str, value: &str, config: Config) -> bool {
    match name {
        "feature" => config != Config::Ship,
        "panic" => config != Config::Ship && value == "unwind",
        _ => false,
    }
}

fn checked_target(atom: &Atom) -> bool {
    match atom {
        Atom::Constant(_) => false,
        Atom::Flag(name) => name == "unix",
        Atom::Value(name, value) => {
            matches!(
                (name.as_str(), value.as_str()),
                ("target_os", "linux")
                    | ("target_family", "unix")
                    | ("target_arch", "x86_64")
                    | ("target_env", "gnu")
                    | ("target_pointer_width", "64")
                    | ("target_endian", "little")
                    | ("target_vendor", "unknown")
            ) || (name == "target_has_atomic"
                && matches!(value.as_str(), "8" | "16" | "32" | "64" | "ptr"))
                || (name == "target_feature" && matches!(value.as_str(), "fxsr" | "sse" | "sse2"))
        }
    }
}

fn value_of(atom: &Atom, config: Config, assignment: &[(String, bool)]) -> bool {
    let key = atom.key();
    assignment
        .iter()
        .find(|(name, _)| *name == key)
        .map_or_else(|| default_value(atom, config), |(_, value)| *value)
}

fn evaluate(nodes: &[Node], config: Config, assignment: &[(String, bool)]) -> bool {
    let mut values = vec![false; nodes.len()];
    for (index, node) in nodes.iter().enumerate().rev() {
        let value = node_value(node, config, assignment, &values);
        set_value(&mut values, index, value);
    }
    values.first().is_some_and(|value| *value)
}

fn node_value(node: &Node, config: Config, assignment: &[(String, bool)], values: &[bool]) -> bool {
    let child = |index: &usize| values.get(*index).is_some_and(|value| *value);
    match node {
        Node::Leaf(atom) => value_of(atom, config, assignment),
        Node::Not(inner) => !child(inner),
        Node::All(items) => items.iter().all(child),
        Node::Any(items) => items.iter().any(child),
    }
}

fn variable_atoms(nodes: &[Node]) -> Vec<Atom> {
    nodes
        .iter()
        .filter_map(|node| match node {
            Node::Leaf(atom) if !matches!(atom, Atom::Constant(_)) => Some(atom.clone()),
            _ => None,
        })
        .fold(Vec::new(), push_distinct)
}

fn push_distinct(mut atoms: Vec<Atom>, atom: Atom) -> Vec<Atom> {
    if !atoms.contains(&atom) {
        atoms.push(atom);
    }
    atoms
}

type Assignment = Vec<(String, bool)>;

fn assignments(atoms: &[Atom]) -> Vec<Assignment> {
    atoms.iter().fold(vec![Assignment::new()], |partials, atom| {
        partials.iter().flat_map(|partial| bind(partial, &atom.key())).collect()
    })
}

fn bind(partial: &Assignment, key: &str) -> [Assignment; 2] {
    [true, false].map(|value| with_binding(partial, key, value))
}

fn with_binding(partial: &Assignment, key: &str, value: bool) -> Assignment {
    let mut next = partial.clone();
    next.push((key.to_owned(), value));
    next
}

fn ship_outcomes(nodes: &[Node], free: impl Fn(&Atom) -> bool) -> Option<Vec<bool>> {
    let atoms = variable_atoms(nodes).into_iter().filter(free).collect::<Vec<_>>();
    (atoms.len() <= MAX_ATOMS).then(|| {
        assignments(&atoms).iter().map(|chosen| evaluate(nodes, Config::Ship, chosen)).collect()
    })
}

fn judge(found: &Found) -> Option<(Rule, String)> {
    let Some(nodes) = &found.nodes else {
        return Some((Rule::HiddenCfg, unreadable_message(&found.text)));
    };
    judge_nodes(found, nodes)
}

fn judge_nodes(found: &Found, nodes: &[Node]) -> Option<(Rule, String)> {
    if mentions_clippy(nodes) {
        return Some((Rule::HiddenCfg, clippy_message(&found.text)));
    }
    match found.site {
        Site::Gate => gate_verdict(&found.text, nodes),
        Site::Expression => {
            branch_changes(nodes).then(|| (Rule::HiddenCfg, expression_message(&found.text)))
        }
        Site::Conditional { listed } => {
            (listed && varies(nodes)).then(|| (Rule::HiddenCfg, conditional_message(&found.text)))
        }
    }
}

fn mentions_clippy(nodes: &[Node]) -> bool {
    nodes.iter().any(
        |node| matches!(node, Node::Leaf(atom) if matches!(atom.name(), "clippy" | "dylint_lib")),
    )
}

fn varies(nodes: &[Node]) -> bool {
    let linted = evaluate(nodes, Config::Lint, &[]);
    evaluate(nodes, Config::Test, &[]) != linted
        || ship_outcomes(nodes, Atom::free_in_ship).is_none_or(|values| values.contains(&!linted))
}

fn branch_changes(nodes: &[Node]) -> bool {
    let features = variable_atoms(nodes)
        .iter()
        .filter(|atom| atom.name() == "feature")
        .map(|atom| (atom.key(), true))
        .collect::<Vec<_>>();
    let tested = evaluate(nodes, Config::Test, &features);
    [Config::Lint, Config::Ship].iter().any(|config| evaluate(nodes, *config, &features) != tested)
}

fn gate_verdict(text: &str, nodes: &[Node]) -> Option<(Rule, String)> {
    if [Config::Lint, Config::Test].iter().all(|config| evaluate(nodes, *config, &[])) {
        return None;
    }
    if ship_outcomes(nodes, Atom::free_in_ship).is_none_or(|values| values.contains(&true)) {
        return Some((Rule::HiddenCfg, hidden_message(text)));
    }
    if ship_outcomes(nodes, |_| true).is_some_and(|values| !values.contains(&true)) {
        return Some((Rule::HiddenCfg, dead_message(text)));
    }
    ship_outcomes(nodes, |atom| atom.free_in_ship() || atom.is_target())
        .is_none_or(|values| values.contains(&true))
        .then(|| (Rule::UncheckedTarget, unchecked_message(text)))
}

fn clippy_message(text: &str) -> String {
    format!(
        "`{text}` mentions the clippy or dylint_lib atom, which makes the checker compile different code than ships; remove the condition."
    )
}

fn unreadable_message(text: &str) -> String {
    format!(
        "The condition `{text}` cannot be read, so this gate cannot be checked; write it as a plain cfg predicate."
    )
}

fn dead_message(text: &str) -> String {
    format!("`cfg({text})` can never be true, so this code is dead; delete it.")
}

fn hidden_message(text: &str) -> String {
    format!(
        "`{text}` holds in a shipped build but not in the lint or test build, so the checker never sees this code; remove the condition or make the code unconditional."
    )
}

fn unchecked_message(text: &str) -> String {
    format!(
        "`{text}` only holds on another target that no check here compiles, so that code ships unchecked; move it to a target-independent design."
    )
}

fn expression_message(text: &str) -> String {
    format!(
        "`cfg!({text})` answers differently in the lint, test and shipped builds, so shipped code takes a path the checks never run; remove it."
    )
}

fn conditional_message(text: &str) -> String {
    format!(
        "`cfg_attr({text}, ..)` switches lint or test attributes on a condition that differs between builds; remove the condition and write the attribute unconditionally."
    )
}

#[cfg(test)]
mod tests {
    use super::{
        clippy_message, conditional_message, dead_message, expression_message, hidden_message,
        review, unchecked_message, unreadable_message,
    };
    use crate::{Change, Rule};

    type Hit = (Rule, u32, String);

    fn scan_at(path: &str, source: &str) -> Vec<Hit> {
        review(&Change { path, before: None, after: Some(source) })
            .into_iter()
            .map(|violation| (violation.rule, violation.line, violation.message))
            .collect()
    }

    fn prod(source: &str) -> Vec<Hit> {
        scan_at("crates/app/src/lib.rs", source)
    }

    fn hidden(line: u32, text: &str) -> Hit {
        (Rule::HiddenCfg, line, hidden_message(text))
    }

    fn unchecked(line: u32, text: &str) -> Hit {
        (Rule::UncheckedTarget, line, unchecked_message(text))
    }

    #[test]
    fn cfg_clippy_gate_is_flagged_at_its_line() {
        assert_eq!(
            prod("#[cfg(clippy)]\nfn a() {}\n"),
            vec![(Rule::HiddenCfg, 1, clippy_message("clippy"))]
        );
    }

    #[test]
    fn not_clippy_gate_is_flagged() {
        assert_eq!(
            prod("fn b() {}\n#[cfg(not(clippy))]\nfn a() {}\n"),
            vec![(Rule::HiddenCfg, 2, clippy_message("not (clippy)"))]
        );
    }

    #[test]
    fn any_mentioning_clippy_is_flagged() {
        assert_eq!(
            prod("#[cfg(any(not(clippy), unix))]\nfn a() {}\n"),
            vec![(Rule::HiddenCfg, 1, clippy_message("any (not (clippy) , unix)"))]
        );
    }

    #[test]
    fn cfg_test_on_a_production_item_is_fine() {
        assert_eq!(prod("#[cfg(test)]\nfn a() {}\n"), vec![]);
    }

    #[test]
    fn not_test_is_hidden() {
        assert_eq!(prod("#[cfg(not(test))]\nfn a() {}\n"), vec![hidden(1, "not (test)")]);
    }

    #[test]
    fn cfg_test_macro_in_production_expression_is_flagged() {
        assert_eq!(
            prod("fn f() -> bool {\n    cfg!(test)\n}\n"),
            vec![(Rule::HiddenCfg, 2, expression_message("test"))]
        );
    }

    #[test]
    fn cfg_clippy_macro_in_expression_is_flagged() {
        assert_eq!(
            prod("fn f() -> bool {\n    cfg!(clippy)\n}\n"),
            vec![(Rule::HiddenCfg, 2, clippy_message("clippy"))]
        );
    }

    #[test]
    fn not_feature_is_hidden() {
        assert_eq!(
            prod("#[cfg(not(feature = \"x\"))]\nfn a() {}\n"),
            vec![hidden(1, "not (feature = \"x\")")]
        );
    }

    #[test]
    fn feature_alone_is_fine() {
        assert_eq!(prod("#[cfg(feature = \"x\")]\nfn a() {}\n"), vec![]);
    }

    #[test]
    fn not_debug_assertions_is_hidden() {
        assert_eq!(
            prod("#[cfg(not(debug_assertions))]\nfn a() {}\n"),
            vec![hidden(1, "not (debug_assertions)")]
        );
    }

    #[test]
    fn debug_assertions_alone_is_fine() {
        assert_eq!(prod("#[cfg(debug_assertions)]\nfn a() {}\n"), vec![]);
    }

    #[test]
    fn checker_only_atoms_that_are_false_everywhere_are_fine() {
        let source = "#[cfg(kani)]\nfn a() {}\n#[cfg(not(kani))]\nfn b() {}\n#[cfg(flux)]\nfn c() {}\n#[cfg(not(flux))]\nfn d() {}\n#[cfg(loom)]\nfn e() {}\n#[cfg(not(loom))]\nfn f() {}\n#[cfg(docsrs)]\nfn g() {}\n#[cfg(not(docsrs))]\nfn h() {}\n#[cfg(not(miri))]\nfn i() {}\n#[cfg(not(verus_keep_ghost))]\nfn j() {}\n";
        assert_eq!(prod(source), vec![]);
    }

    #[test]
    fn any_with_no_arguments_is_dead_code() {
        assert_eq!(
            prod("#[cfg(any())]\nfn a() {}\n"),
            vec![(Rule::HiddenCfg, 1, dead_message("any ()"))]
        );
    }

    #[test]
    fn cfg_false_is_dead_code() {
        assert_eq!(
            prod("#[cfg(false)]\nfn a() {}\n"),
            vec![(Rule::HiddenCfg, 1, dead_message("false"))]
        );
    }

    #[test]
    fn cfg_true_is_fine() {
        assert_eq!(prod("#[cfg(true)]\nfn a() {}\n"), vec![]);
    }

    #[test]
    fn windows_gate_is_unchecked_target() {
        assert_eq!(prod("#[cfg(windows)]\nfn a() {}\n"), vec![unchecked(1, "windows")]);
    }

    #[test]
    fn not_unix_is_unchecked_target() {
        assert_eq!(prod("#[cfg(not(unix))]\nfn a() {}\n"), vec![unchecked(1, "not (unix)")]);
    }

    #[test]
    fn target_os_macos_is_unchecked_target() {
        assert_eq!(
            prod("#[cfg(target_os = \"macos\")]\nfn a() {}\n"),
            vec![unchecked(1, "target_os = \"macos\"")]
        );
    }

    #[test]
    fn linux_and_unix_gates_are_fine() {
        assert_eq!(
            prod(
                "#[cfg(unix)]\nfn a() {}\n#[cfg(all(unix, target_os = \"linux\"))]\nfn b() {}\n#[cfg(target_pointer_width = \"64\")]\nfn c() {}\n"
            ),
            vec![]
        );
    }

    #[test]
    fn not_windows_is_fine_because_the_checked_target_compiles_it() {
        assert_eq!(prod("#[cfg(not(windows))]\nfn a() {}\n"), vec![]);
    }

    #[test]
    fn unknown_atom_is_hidden() {
        assert_eq!(prod("#[cfg(tokio_unstable)]\nfn a() {}\n"), vec![hidden(1, "tokio_unstable")]);
    }

    #[test]
    fn panic_abort_is_hidden_and_panic_unwind_is_fine() {
        assert_eq!(
            prod("#[cfg(panic = \"abort\")]\nfn a() {}\n#[cfg(panic = \"unwind\")]\nfn b() {}\n"),
            vec![hidden(1, "panic = \"abort\"")]
        );
    }

    #[test]
    fn cfg_attr_allow_under_debug_assertions_is_flagged() {
        assert_eq!(
            prod("#[cfg_attr(debug_assertions, allow(dead_code))]\nfn a() {}\n"),
            vec![(Rule::HiddenCfg, 1, conditional_message("debug_assertions"))]
        );
    }

    #[test]
    fn cfg_attr_expect_under_not_feature_is_flagged() {
        assert_eq!(
            prod("#[cfg_attr(not(feature = \"x\"), expect(dead_code))]\nstruct S;\n"),
            vec![(Rule::HiddenCfg, 1, conditional_message("not (feature = \"x\")"))]
        );
    }

    #[test]
    fn cfg_attr_derive_under_feature_is_fine() {
        assert_eq!(prod("#[cfg_attr(feature = \"serde\", derive(Debug))]\nstruct S;\n"), vec![]);
    }

    #[test]
    fn cfg_attr_derive_under_test_is_fine() {
        assert_eq!(prod("#[cfg_attr(test, derive(Debug))]\nstruct S;\n"), vec![]);
    }

    #[test]
    fn cfg_attr_allow_under_unix_is_fine() {
        assert_eq!(prod("#[cfg_attr(unix, allow(dead_code))]\nfn a() {}\n"), vec![]);
    }

    #[test]
    fn nested_cfg_inside_cfg_attr_is_judged_as_a_gate() {
        assert_eq!(
            prod("#[cfg_attr(unix, cfg(windows))]\nfn a() {}\n"),
            vec![unchecked(1, "unix")]
        );
    }

    #[test]
    fn cfg_if_feature_fallback_is_hidden() {
        assert_eq!(
            prod(
                "cfg_if::cfg_if! {\n    if #[cfg(feature = \"x\")] {\n        fn a() {}\n    } else {\n        fn b() {}\n    }\n}\n"
            ),
            vec![hidden(4, "every earlier arm is false")]
        );
    }

    #[test]
    fn cfg_if_unix_fallback_is_unchecked_target() {
        assert_eq!(
            prod(
                "cfg_if::cfg_if! {\n    if #[cfg(unix)] {\n        fn a() {}\n    } else {\n        fn b() {}\n    }\n}\n"
            ),
            vec![unchecked(4, "every earlier arm is false")]
        );
    }

    #[test]
    fn cfg_if_with_only_a_unix_arm_is_fine() {
        assert_eq!(
            prod("cfg_if::cfg_if! {\n    if #[cfg(unix)] {\n        fn a() {}\n    }\n}\n"),
            vec![]
        );
    }

    #[test]
    fn cfg_select_wildcard_after_feature_arm_is_hidden() {
        assert_eq!(
            prod(
                "cfg_select! {\n    feature = \"x\" => { fn a() {} }\n    _ => { fn b() {} }\n}\n"
            ),
            vec![hidden(3, "every earlier arm is false")]
        );
    }

    #[test]
    fn cfg_inside_a_macro_rules_body_is_flagged() {
        assert_eq!(
            prod(
                "macro_rules! m {\n    () => {\n        #[cfg(not(test))]\n        fn x() {}\n    };\n}\n"
            ),
            vec![hidden(3, "not (test)")]
        );
    }

    #[test]
    fn statement_attribute_is_flagged() {
        assert_eq!(
            prod("fn f() {\n    #[cfg(clippy)]\n    let x = 1;\n    let _ = x;\n}\n"),
            vec![(Rule::HiddenCfg, 2, clippy_message("clippy"))]
        );
    }

    #[test]
    fn match_arm_attribute_is_flagged() {
        assert_eq!(
            prod(
                "fn f(v: u8) -> u8 {\n    match v {\n        #[cfg(not(test))]\n        1 => 2,\n        _ => 0,\n    }\n}\n"
            ),
            vec![hidden(3, "not (test)")]
        );
    }

    #[test]
    fn struct_field_attribute_is_flagged() {
        assert_eq!(
            prod("struct S {\n    #[cfg(not(test))]\n    a: u8,\n}\n"),
            vec![hidden(2, "not (test)")]
        );
    }

    #[test]
    fn inner_attribute_on_a_module_is_flagged() {
        assert_eq!(prod("mod m {\n    #![cfg(not(test))]\n}\n"), vec![hidden(2, "not (test)")]);
    }

    #[test]
    fn test_module_is_not_scanned() {
        assert_eq!(
            prod("#[cfg(test)]\nmod tests {\n    #[cfg(clippy)]\n    fn a() {}\n}\n"),
            vec![]
        );
    }

    #[test]
    fn test_function_is_not_scanned() {
        assert_eq!(prod("#[test]\nfn a() {\n    #[cfg(clippy)]\n    let x = 1;\n}\n"), vec![]);
    }

    #[test]
    fn test_directory_and_build_script_are_not_scanned() {
        assert_eq!(scan_at("crates/app/tests/it.rs", "#[cfg(clippy)]\nfn a() {}\n"), vec![]);
        assert_eq!(scan_at("crates/app/build.rs", "#[cfg(clippy)]\nfn a() {}\n"), vec![]);
    }

    #[test]
    fn raw_identifier_does_not_evade() {
        assert_eq!(prod("#[cfg(not(r#test))]\nfn a() {}\n"), vec![hidden(1, "not (r#test)")]);
    }

    #[test]
    fn odd_spacing_does_not_evade() {
        assert_eq!(prod("#[cfg(  not ( test )  )]\nfn a() {}\n"), vec![hidden(1, "not (test)")]);
    }

    #[test]
    fn unreadable_condition_is_hidden() {
        assert_eq!(
            prod("#[cfg(feature = )]\nfn a() {}\n"),
            vec![(Rule::HiddenCfg, 1, unreadable_message("feature ="))]
        );
    }

    #[test]
    fn expression_that_ships_a_different_branch_is_flagged() {
        for text in ["debug_assertions", "overflow_checks", "not (debug_assertions)"] {
            assert_eq!(
                prod(&format!("fn f() -> bool {{\n    cfg!({text})\n}}\n")),
                vec![(Rule::HiddenCfg, 2, expression_message(text))]
            );
        }
    }

    #[test]
    fn feature_expression_is_fine() {
        assert_eq!(prod("fn f() -> bool {\n    cfg!(feature = \"x\")\n}\n"), vec![]);
    }

    #[test]
    fn gate_in_an_included_fragment_is_flagged() {
        assert_eq!(
            prod("{\n    #[cfg(not(clippy))]\n    let x = cfg!(test);\n    x\n}\n"),
            vec![
                (Rule::HiddenCfg, 2, clippy_message("not (clippy)")),
                (Rule::HiddenCfg, 3, expression_message("test")),
            ]
        );
    }

    #[test]
    fn honest_fragment_and_plain_call_named_cfg_are_fine() {
        assert_eq!(prod("{\n    #[cfg(unix)]\n    let x = cfg(clippy);\n    x\n}\n"), vec![]);
    }

    #[test]
    fn code_after_a_shebang_line_is_scanned() {
        assert_eq!(
            prod("#!/bin/x \"\n#[cfg(not(test))]\nfn a() {}\nconst A: &str = \"\";\n"),
            vec![hidden(2, "not (test)")]
        );
    }

    #[test]
    fn module_named_build_under_src_is_scanned() {
        assert_eq!(
            scan_at("crates/app/src/build.rs", "#[cfg(not(test))]\nfn a() {}\n"),
            vec![hidden(1, "not (test)")]
        );
    }

    #[test]
    fn more_conditions_than_can_be_tried_are_hidden() {
        let atoms = (0..11).map(|at| format!("a{at}")).collect::<Vec<_>>().join(" , ");
        assert_eq!(
            prod(&format!("#[cfg(any({atoms}))]\nfn a() {{}}\n")),
            vec![hidden(1, &format!("any ({atoms})"))]
        );
        assert_eq!(
            prod(&format!("#[cfg(all(windows, any({atoms})))]\nfn a() {{}}\n")),
            vec![hidden(1, &format!("all (windows , any ({atoms}))"))]
        );
    }

    #[test]
    fn long_list_of_targets_is_only_informational_and_fine_with_linux() {
        let targets = (0..11).map(|at| format!("target_os = \"o{at}\"")).collect::<Vec<_>>();
        let list = targets.join(" , ");
        assert_eq!(
            prod(&format!("#[cfg(any({list}))]\nfn a() {{}}\n")),
            vec![unchecked(1, &format!("any ({list})"))]
        );
        assert_eq!(
            prod(&format!("#[cfg(any({list} , target_os = \"linux\"))]\nfn a() {{}}\n")),
            vec![]
        );
    }

    #[test]
    fn long_mix_of_targets_and_flags_that_cannot_hold_on_linux_is_informational() {
        let targets = (0..11).map(|at| format!("target_os = \"o{at}\"")).collect::<Vec<_>>();
        let text = format!("all (backend , any ({}))", targets.join(" , "));
        assert_eq!(prod(&format!("#[cfg({text})]\nfn a() {{}}\n")), vec![unchecked(1, &text)]);
    }

    #[test]
    fn documentation_and_macro_plumbing_are_fine() {
        assert_eq!(prod("#[cfg(doc)]\nuse a::B;\n"), vec![]);
        assert_eq!(
            prod("macro_rules! m {\n    ($(#[cfg $c:tt])*) => { $(#[cfg $c])* };\n}\n"),
            vec![]
        );
        assert_eq!(prod("m! {\n    #[cfg_attr(docsrs, doc(cfg(windows)))]\n}\n"), vec![]);
    }

    #[test]
    fn qualified_builtin_attributes_are_read() {
        assert_eq!(
            prod("#[core::prelude::v1::cfg(not(test))]\nfn a() {}\n"),
            vec![hidden(1, "not (test)")]
        );
        assert_eq!(
            prod("#[cfg_attr(unix, core::prelude::v1::cfg(not(test)))]\nfn a() {}\n"),
            vec![hidden(1, "unix")]
        );
    }

    #[test]
    fn path_that_changes_with_the_build_is_flagged() {
        for text in ["feature = \"x\"", "not (overflow_checks)", "not (panic = \"unwind\")"] {
            assert_eq!(
                prod(&format!("#[cfg_attr({text}, path = \"other.rs\")]\nmod m;\n")),
                vec![(Rule::HiddenCfg, 1, conditional_message(text))]
            );
        }
        assert_eq!(prod("#[cfg_attr(windows, path = \"w.rs\")]\nmod m;\n"), vec![]);
        assert_eq!(prod("#[cfg_attr(miri, ignore)]\nfn m() {}\n"), vec![]);
    }

    #[test]
    fn cfg_if_arms_are_read_under_any_macro_name() {
        assert_eq!(
            prod(
                "pick! {\n    if #[cfg(feature = \"x\")] {\n        fn a() {}\n    } else {\n        fn b() {}\n    }\n}\n"
            ),
            vec![hidden(4, "every earlier arm is false")]
        );
    }

    #[test]
    fn cfg_select_arm_without_braces_is_read_to_its_comma() {
        assert_eq!(
            prod(
                "const A: u8 = cfg_select! {\n    windows => if true { 1 } else { 2 },\n    _ => 3,\n};\n"
            ),
            vec![unchecked(2, "windows")]
        );
    }

    #[test]
    fn gate_inside_an_attribute_argument_is_flagged() {
        assert_eq!(
            prod("struct A {\n    #[arg(default_value_t = cfg!(test))]\n    a: bool,\n}\n"),
            vec![(Rule::HiddenCfg, 2, expression_message("test"))]
        );
    }

    #[test]
    fn cfg_windows_expression_is_fine() {
        assert_eq!(prod("fn f() -> bool {\n    cfg!(windows)\n}\n"), vec![]);
    }

    #[test]
    fn honest_unix_linux_gate_is_not_flagged_by_any_rule() {
        assert_eq!(prod("#[cfg(all(unix, target_pointer_width = \"64\"))]\nfn a() {}\n"), vec![]);
    }
}
