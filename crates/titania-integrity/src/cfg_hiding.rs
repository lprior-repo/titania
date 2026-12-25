use crate::{
    Change, Rule, Violation,
    source::{
        is_rust, is_test_attribute, is_test_module, is_test_path, line_of, line_of_node, parse,
    },
};
use proc_macro2::{Delimiter, Group, Span, TokenStream, TokenTree};
use quote::{ToTokens, quote};
use std::{ffi::OsStr, path::Path};
use syn::{
    Attribute, Expr, ImplItemFn, ItemFn, ItemMod, Lit, Macro, Meta, MetaList, ext::IdentExt,
    visit::Visit,
};

const MAX_ATOMS: usize = 10;
const SHIPPED_OFF: &[&str] = &[
    "clippy",
    "dylint_lib",
    "test",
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
const CONDITION_ATOMS: &[&str] = &["clippy", "dylint_lib", "test", "debug_assertions"];
const CONFIGURING_ATTRIBUTES: &[&str] = &["allow", "expect", "warn", "cfg", "path", "ignore"];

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Plain,
    IfArms,
    SelectArms,
}

struct Found {
    line: u32,
    text: String,
    site: Site,
    nodes: Option<Vec<Node>>,
}

struct Arm {
    line: u32,
    predicate: Option<TokenStream>,
}

#[derive(Default)]
struct ArmScan {
    arms: Vec<Arm>,
    buffer: Vec<TokenTree>,
    eq: Option<TokenTree>,
    in_body: bool,
}

#[derive(Default)]
struct Scanner {
    found: Vec<Found>,
}

#[must_use]
pub fn review(change: &Change<'_>) -> Vec<Violation> {
    let Some(source) = change.after.filter(|_| is_checked_file(change.path)) else {
        return Vec::new();
    };
    let Some(file) = parse(source) else {
        return Vec::new();
    };
    let mut scanner = Scanner::default();
    scanner.visit_file(&file);
    scanner
        .found
        .iter()
        .filter_map(|found| {
            judge(found)
                .map(|(rule, message)| Violation::new(rule, change.path, found.line, message))
        })
        .collect()
}

fn is_checked_file(path: &str) -> bool {
    is_rust(path)
        && !is_test_path(path)
        && Path::new(path).file_name().and_then(OsStr::to_str) != Some("build.rs")
}

fn when(keep: bool, visit: impl FnOnce()) {
    if keep {
        visit();
    }
}

impl<'ast> Visit<'ast> for Scanner {
    fn visit_item_mod(&mut self, node: &'ast ItemMod) {
        when(!is_test_module(&node.attrs), || syn::visit::visit_item_mod(self, node));
    }

    fn visit_item_fn(&mut self, node: &'ast ItemFn) {
        when(!node.attrs.iter().any(is_test_attribute), || syn::visit::visit_item_fn(self, node));
    }

    fn visit_impl_item_fn(&mut self, node: &'ast ImplItemFn) {
        let keep = !node.attrs.iter().any(is_test_attribute);
        when(keep, || syn::visit::visit_impl_item_fn(self, node));
    }

    fn visit_attribute(&mut self, node: &'ast Attribute) {
        self.found.extend(attribute_findings(node));
    }

    fn visit_macro(&mut self, node: &'ast Macro) {
        self.found.extend(macro_findings(node));
    }
}

fn attribute_findings(attribute: &Attribute) -> Vec<Found> {
    match &attribute.meta {
        Meta::List(list) => conditional_findings(
            &last_name(&list.path),
            line_of_node(attribute),
            list.tokens.clone(),
        ),
        _ => Vec::new(),
    }
}

fn conditional_findings(name: &str, line: u32, args: TokenStream) -> Vec<Found> {
    match name {
        "cfg" => vec![found(line, args, Site::Gate)],
        "cfg_attr" => cfg_attr_findings(line, args),
        _ => Vec::new(),
    }
}

fn cfg_attr_findings(line: u32, args: TokenStream) -> Vec<Found> {
    let mut parts = split_commas(args).into_iter();
    let Some(predicate) = parts.next() else {
        return Vec::new();
    };
    let attributes: Vec<TokenStream> = parts.collect();
    let listed = attributes.iter().any(is_listed);
    let mut out = vec![Found {
        line,
        text: predicate.to_string(),
        site: Site::Conditional { listed },
        nodes: build(predicate.clone()),
    }];
    out.extend(attributes.iter().filter_map(cfg_inside).map(|inner| Found {
        line,
        text: predicate.to_string(),
        site: Site::Gate,
        nodes: build(quote!(all(#predicate, #inner))),
    }));
    out
}

fn is_listed(attribute: &TokenStream) -> bool {
    first_ident(attribute).is_some_and(|name| CONFIGURING_ATTRIBUTES.contains(&name.as_str()))
}

fn first_ident(stream: &TokenStream) -> Option<String> {
    match stream.clone().into_iter().next() {
        Some(TokenTree::Ident(ident)) => Some(ident.unraw().to_string()),
        _ => None,
    }
}

fn cfg_inside(attribute: &TokenStream) -> Option<TokenStream> {
    let trees: Vec<TokenTree> = attribute.clone().into_iter().collect();
    match trees.as_slice() {
        [TokenTree::Ident(name), TokenTree::Group(args)] if name.unraw() == "cfg" => {
            Some(args.stream())
        }
        _ => None,
    }
}

fn macro_findings(mac: &Macro) -> Vec<Found> {
    let name = last_name(&mac.path);
    if name == "cfg" {
        return vec![found(line_of_node(mac), mac.tokens.clone(), Site::Expression)];
    }
    scan_all(mac.tokens.clone(), arms_mode(&name).map_or(Mode::Plain, |mode| mode))
}

fn arms_mode(name: &str) -> Option<Mode> {
    match name {
        "cfg_if" => Some(Mode::IfArms),
        "cfg_select" => Some(Mode::SelectArms),
        _ => None,
    }
}

fn scan_all(root: TokenStream, mode: Mode) -> Vec<Found> {
    let mut out = Vec::new();
    let mut pending = vec![(root, mode)];
    while let Some((stream, mode)) = pending.pop() {
        let trees: Vec<TokenTree> = stream.into_iter().collect();
        out.extend(stream_findings(&trees, mode));
        pending.extend(nested_groups(&trees, mode));
    }
    out
}

fn stream_findings(trees: &[TokenTree], mode: Mode) -> Vec<Found> {
    match mode {
        Mode::Plain => plain_findings(trees),
        Mode::IfArms => effective_arms(if_arms(trees)),
        Mode::SelectArms => effective_arms(select_arms(trees)),
    }
}

fn plain_findings(trees: &[TokenTree]) -> Vec<Found> {
    let attributes = trees.windows(2).flat_map(|pair| match pair {
        [TokenTree::Ident(name), TokenTree::Group(group)]
            if group.delimiter() == Delimiter::Parenthesis =>
        {
            conditional_findings(&name.unraw().to_string(), line_of(name.span()), group.stream())
        }
        _ => Vec::new(),
    });
    let expressions = trees.windows(3).filter_map(|triple| match triple {
        [TokenTree::Ident(name), TokenTree::Punct(bang), TokenTree::Group(group)]
            if name.unraw() == "cfg" && bang.as_char() == '!' =>
        {
            Some(found(line_of(name.span()), group.stream(), Site::Expression))
        }
        _ => None,
    });
    attributes.chain(expressions).collect()
}

fn nested_groups(trees: &[TokenTree], mode: Mode) -> Vec<(TokenStream, Mode)> {
    let positions = arm_positions(trees);
    trees
        .iter()
        .enumerate()
        .filter_map(|(index, tree)| match tree {
            TokenTree::Group(group) if !skipped(mode, group) => {
                let inner = positions
                    .iter()
                    .find(|(at, _)| *at == index)
                    .map_or(Mode::Plain, |(_, inner)| *inner);
                Some((group.stream(), inner))
            }
            _ => None,
        })
        .collect()
}

fn skipped(mode: Mode, group: &Group) -> bool {
    mode != Mode::Plain && group.delimiter() == Delimiter::Bracket
}

fn arm_positions(trees: &[TokenTree]) -> Vec<(usize, Mode)> {
    trees
        .windows(3)
        .enumerate()
        .filter_map(|(index, window)| match window {
            [TokenTree::Ident(name), TokenTree::Punct(bang), TokenTree::Group(_)]
                if bang.as_char() == '!' =>
            {
                arms_mode(&name.unraw().to_string()).map(|mode| (index.saturating_add(2), mode))
            }
            _ => None,
        })
        .collect()
}

fn if_arms(trees: &[TokenTree]) -> Vec<Arm> {
    trees
        .windows(2)
        .filter_map(|pair| match pair {
            [TokenTree::Punct(hash), TokenTree::Group(attribute)] if hash.as_char() == '#' => {
                attribute_arm(hash.span(), attribute)
            }
            [TokenTree::Ident(keyword), TokenTree::Group(body)]
                if keyword == "else" && body.delimiter() == Delimiter::Brace =>
            {
                Some(Arm { line: line_of(keyword.span()), predicate: None })
            }
            _ => None,
        })
        .collect()
}

fn attribute_arm(span: Span, attribute: &Group) -> Option<Arm> {
    cfg_inside(&attribute.stream())
        .map(|predicate| Arm { line: line_of(span), predicate: Some(predicate) })
}

fn select_arms(trees: &[TokenTree]) -> Vec<Arm> {
    trees.iter().fold(ArmScan::default(), feed).arms
}

fn feed(scan: ArmScan, tree: &TokenTree) -> ArmScan {
    if scan.in_body {
        return ArmScan { in_body: !(is_comma(tree) || is_brace(tree)), ..scan };
    }
    if is_punct(tree, '=') {
        return ArmScan { eq: Some(tree.clone()), ..scan };
    }
    if is_punct(tree, '>') && scan.eq.is_some() {
        return open_body(scan);
    }
    plain_step(scan, tree)
}

fn open_body(scan: ArmScan) -> ArmScan {
    let arm = select_arm(&scan.buffer);
    let mut arms = scan.arms;
    arms.push(arm);
    ArmScan { arms, buffer: Vec::new(), eq: None, in_body: true }
}

fn plain_step(mut scan: ArmScan, tree: &TokenTree) -> ArmScan {
    scan.buffer.extend(scan.eq.take());
    if !is_comma(tree) {
        scan.buffer.push(tree.clone());
    }
    scan
}

fn is_punct(tree: &TokenTree, symbol: char) -> bool {
    matches!(tree, TokenTree::Punct(punct) if punct.as_char() == symbol)
}

fn select_arm(buffer: &[TokenTree]) -> Arm {
    let line = buffer.first().map_or(0, |tree| line_of(tree.span()));
    let predicate = match buffer {
        [TokenTree::Ident(name)] if name == "_" => None,
        _ => Some(buffer.iter().cloned().collect()),
    };
    Arm { line, predicate }
}

fn effective_arms(arms: Vec<Arm>) -> Vec<Found> {
    let mut earlier: Vec<TokenStream> = Vec::new();
    arms.into_iter()
        .map(|arm| {
            let found = arm_found(&arm, &earlier);
            earlier.extend(arm.predicate);
            found
        })
        .collect()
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

fn split_commas(stream: TokenStream) -> Vec<TokenStream> {
    let (parts, current) = stream.into_iter().fold((Vec::new(), TokenStream::new()), split_step);
    push_nonempty(parts, current)
}

fn split_step(
    (mut parts, mut current): (Vec<TokenStream>, TokenStream),
    tree: TokenTree,
) -> (Vec<TokenStream>, TokenStream) {
    if is_comma(&tree) {
        parts.push(std::mem::take(&mut current));
    } else {
        current.extend(std::iter::once(tree));
    }
    (parts, current)
}

fn push_nonempty(mut parts: Vec<TokenStream>, current: TokenStream) -> Vec<TokenStream> {
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

fn is_comma(tree: &TokenTree) -> bool {
    matches!(tree, TokenTree::Punct(punct) if punct.as_char() == ',')
}

fn is_brace(tree: &TokenTree) -> bool {
    matches!(tree, TokenTree::Group(group) if group.delimiter() == Delimiter::Brace)
}

fn last_name(path: &syn::Path) -> String {
    path.segments.last().map_or_else(String::new, |segment| segment.ident.unraw().to_string())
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
        _ => syn::parse2::<Meta>(stream).map_or_else(|_| None, classify_meta),
    }
}

fn classify_meta(meta: Meta) -> Option<Shape> {
    match meta {
        Meta::Path(path) => Some(Shape::Leaf(Atom::Flag(path_text(&path)))),
        Meta::NameValue(pair) => {
            Some(Shape::Leaf(Atom::Value(path_text(&pair.path), value_text(&pair.value))))
        }
        Meta::List(list) => classify_list(&list),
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

fn outcomes(nodes: &[Node], config: Config, atoms: &[Atom]) -> Option<Vec<bool>> {
    if atoms.len() > MAX_ATOMS {
        return None;
    }
    Some(assignments(atoms).iter().map(|assignment| evaluate(nodes, config, assignment)).collect())
}

fn ship_outcomes(nodes: &[Node], include_target: bool) -> Option<Vec<bool>> {
    let atoms: Vec<Atom> = variable_atoms(nodes)
        .into_iter()
        .filter(|atom| atom.free_in_ship() || (include_target && atom.is_target()))
        .collect();
    outcomes(nodes, Config::Ship, &atoms)
}

fn is_dead(nodes: &[Node]) -> bool {
    outcomes(nodes, Config::Ship, &variable_atoms(nodes))
        .is_some_and(|values| !values.contains(&true))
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
        Site::Expression => expression_verdict(&found.text, nodes),
        Site::Conditional { listed } => (listed && mentions_condition(nodes))
            .then(|| (Rule::HiddenCfg, conditional_message(&found.text))),
    }
}

fn mentions_clippy(nodes: &[Node]) -> bool {
    nodes.iter().any(
        |node| matches!(node, Node::Leaf(atom) if matches!(atom.name(), "clippy" | "dylint_lib")),
    )
}

fn mentions_condition(nodes: &[Node]) -> bool {
    nodes.iter().any(|node| match node {
        Node::Leaf(atom) => CONDITION_ATOMS.contains(&atom.name()),
        Node::Not(inner) => nodes
            .get(*inner)
            .is_some_and(|child| matches!(child, Node::Leaf(atom) if atom.name() == "feature")),
        _ => false,
    })
}

fn gate_verdict(text: &str, nodes: &[Node]) -> Option<(Rule, String)> {
    if is_dead(nodes) {
        return Some((Rule::HiddenCfg, dead_message(text)));
    }
    match ship_outcomes(nodes, false) {
        None => Some((Rule::HiddenCfg, hidden_message(text))),
        Some(values) if values.contains(&true) => hidden_unless_checked(text, nodes),
        Some(_) => unchecked_target(text, nodes),
    }
}

fn hidden_unless_checked(text: &str, nodes: &[Node]) -> Option<(Rule, String)> {
    let checked = evaluate(nodes, Config::Lint, &[]) && evaluate(nodes, Config::Test, &[]);
    (!checked).then(|| (Rule::HiddenCfg, hidden_message(text)))
}

fn unchecked_target(text: &str, nodes: &[Node]) -> Option<(Rule, String)> {
    ship_outcomes(nodes, true)
        .is_some_and(|values| values.contains(&true))
        .then(|| (Rule::UncheckedTarget, unchecked_message(text)))
}

fn expression_verdict(text: &str, nodes: &[Node]) -> Option<(Rule, String)> {
    (evaluate(nodes, Config::Lint, &[]) != evaluate(nodes, Config::Test, &[]))
        .then(|| (Rule::HiddenCfg, expression_message(text)))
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
        "`cfg!({text})` answers differently in the lint and test builds, so production code takes a path the checker does not run; remove it."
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
    fn cfg_debug_assertions_expression_is_fine() {
        assert_eq!(prod("fn f() -> bool {\n    cfg!(debug_assertions)\n}\n"), vec![]);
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
