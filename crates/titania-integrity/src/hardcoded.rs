use crate::{
    Change, Rule, Violation,
    new_tests::{macro_args, macro_name, run_if, visit_args},
    source::{
        is_rust, is_test_attribute, is_test_module, is_test_path, line_of_node, parse,
        test_functions, tokens,
    },
};
use std::collections::{BTreeMap, BTreeSet};
use syn::{
    Arm, Attribute, BinOp, Block, Expr, ExprBinary, ExprCall, ExprIf, ExprIndex, ExprLet, ExprLit,
    ExprMatch, ExprMethodCall, ExprPath, ExprReturn, ExprStruct, ExprTuple, ExprUnary, File,
    ImplItemFn, ItemConst, ItemFn, ItemMod, ItemStatic, Lit, Local, Macro, Meta, Pat, PatIdent,
    Stmt, TraitItemFn, UnOp,
    visit::{self, Visit},
};

const TRIVIAL: [&str; 6] = ["0", "1", "-1", "\"\"", "true", "false"];
const LOOKUP_MARGIN: usize = 3;
const MAX_HOPS: usize = 3;

type Name = (String, Vec<String>);
type Names = Vec<Name>;
type Sources<'a> = Vec<(&'a str, File)>;

struct Example {
    function: String,
    input: Vec<String>,
    expected: Vec<String>,
    expected_tokens: String,
    text: String,
}

struct Branch {
    path: String,
    line: u32,
    lits: Vec<String>,
    body: Vec<String>,
    body_tokens: String,
    key: String,
    group: usize,
}

struct Function {
    name: String,
    is_table: bool,
    branches: Vec<Branch>,
    calls: BTreeSet<String>,
    computes: bool,
}

#[must_use]
pub fn review(changes: &[Change<'_>]) -> Vec<Violation> {
    let known: BTreeSet<String> = functions(changes, |change| change.before)
        .into_iter()
        .flat_map(|function| function.branches)
        .map(|branch| branch.key)
        .collect();
    let functions = functions(changes, |change| change.after);
    let mut index: BTreeMap<&str, Vec<&Function>> = BTreeMap::new();
    for function in &functions {
        index.entry(&function.name).or_default().push(function);
    }
    let examples = by_function(collect_examples(changes));
    let mut seen = BTreeSet::new();
    examples
        .iter()
        .flat_map(|(name, own)| violations_for(name, own, &index, &known))
        .filter(|found| seen.insert((found.path.clone(), found.line)))
        .collect()
}

fn by_function(examples: Vec<Example>) -> BTreeMap<String, Vec<Example>> {
    examples.into_iter().fold(BTreeMap::new(), |mut grouped, example| {
        grouped.entry(example.function.clone()).or_insert_with(Vec::new).push(example);
        grouped
    })
}

fn violations_for(
    name: &str,
    own: &[Example],
    index: &BTreeMap<&str, Vec<&Function>>,
    known: &BTreeSet<String>,
) -> Vec<Violation> {
    let computes = index.get(name).into_iter().flatten().any(|function| function.computes);
    let live: Vec<(&Branch, bool)> = reachable(name, index)
        .into_iter()
        .flat_map(|function| {
            let direct = function.name == name || function.is_table;
            let trusted = !direct || computes || function.computes;
            function.branches.iter().map(move |branch| (branch, trusted))
        })
        .filter(|(branch, _)| !known.contains(&branch.key))
        .filter(|(branch, _)| branch.group < own.len().saturating_add(LOOKUP_MARGIN))
        .collect();
    let matched =
        own.iter().filter(|example| live.iter().any(|(branch, _)| hits(branch, example))).count();
    let answered = |branch: &Branch, trusted: bool| {
        own.iter().find(|example| hits(branch, example) && flags(example, matched, trusted))
    };
    live.iter()
        .filter_map(|&(branch, trusted)| answered(branch, trusted).map(|example| (branch, example)))
        .map(|(branch, example)| {
            let text = message(name, example);
            Violation::new(Rule::HardcodedAnswer, &branch.path, branch.line, text)
        })
        .collect()
}

fn reachable<'a>(name: &'a str, index: &BTreeMap<&str, Vec<&'a Function>>) -> Vec<&'a Function> {
    let mut seen: BTreeSet<&str> = BTreeSet::from([name]);
    let mut found: Vec<&Function> = Vec::new();
    let mut frontier: BTreeSet<&str> = BTreeSet::from([name]);
    for _ in 0..=MAX_HOPS {
        let reached: Vec<&Function> =
            frontier.iter().filter_map(|name| index.get(name)).flatten().copied().collect();
        frontier = reached
            .iter()
            .flat_map(|function| function.calls.iter().map(String::as_str))
            .filter(|called| seen.insert(called))
            .collect();
        found.extend(reached);
    }
    found
}

fn message(name: &str, example: &Example) -> String {
    format!(
        "`{name}` hard-codes the answer that the test expects for `{}`; compute the result from the input instead of matching on it.",
        example.text
    )
}

fn hits(branch: &Branch, example: &Example) -> bool {
    if example.expected.is_empty() {
        return branch.lits == example.input && branch.body_tokens == example.expected_tokens;
    }
    branch.lits.iter().chain(&branch.body).eq(example.input.iter().chain(&example.expected))
}

fn flags(example: &Example, matched: usize, trusted: bool) -> bool {
    if example.expected.is_empty() {
        return matched >= 2 && !example.input.iter().all(|lit| lit.starts_with('"'));
    }
    let trivial =
        example.input.iter().chain(&example.expected).all(|lit| TRIVIAL.contains(&lit.as_str()));
    !trivial || (matched >= 2 && !trusted)
}

fn functions<'a>(
    changes: &[Change<'a>],
    text: impl Fn(&Change<'a>) -> Option<&'a str>,
) -> Vec<Function> {
    let sources: Sources<'_> = changes
        .iter()
        .filter(|change| is_rust(change.path) && !is_test_path(change.path))
        .filter_map(|change| text(change).and_then(parse).map(|file| (change.path, file)))
        .collect();
    let mut constants = Constants::default();
    for (_, file) in &sources {
        constants.visit_file(file);
    }
    sources
        .iter()
        .flat_map(|(path, file)| {
            let mut scan = Production { path, constants: &constants.0, found: Vec::new() };
            scan.visit_file(file);
            scan.found
        })
        .collect()
}

#[derive(Default)]
struct Constants(Names);

impl<'ast> Visit<'ast> for Constants {
    fn visit_item_const(&mut self, node: &'ast ItemConst) {
        self.0.push((node.ident.to_string(), Lits::new(&[], &[]).of(&node.expr)));
    }

    fn visit_item_static(&mut self, node: &'ast ItemStatic) {
        self.0.push((node.ident.to_string(), Lits::new(&[], &[]).of(&node.expr)));
    }
}

struct Production<'a> {
    path: &'a str,
    constants: &'a Names,
    found: Vec<Function>,
}

impl Production<'_> {
    fn add(&mut self, name: String, is_table: bool, walk: impl FnOnce(&mut Walk<'_>)) {
        let mut state = Walk {
            path: self.path,
            name: &name,
            constants: self.constants,
            lets: Vec::new(),
            branches: Vec::new(),
            entries: Vec::new(),
            calls: BTreeSet::new(),
            computes: false,
        };
        walk(&mut state);
        let Walk { mut branches, entries, calls, computes, .. } = state;
        let group = entries.len();
        branches.extend(entries.into_iter().map(|entry| Branch { group, ..entry }));
        self.found.push(Function { name, is_table, branches, calls, computes });
    }

    fn add_function(&mut self, attrs: &[Attribute], name: &syn::Ident, block: &Block) {
        let test = attrs.iter().any(is_test_attribute);
        run_if(!test, || self.add(name.to_string(), false, |walk| walk.visit_block(block)));
    }
}

impl<'ast> Visit<'ast> for Production<'_> {
    fn visit_item_fn(&mut self, node: &'ast ItemFn) {
        self.add_function(&node.attrs, &node.sig.ident, &node.block);
        visit::visit_item_fn(self, node);
    }

    fn visit_impl_item_fn(&mut self, node: &'ast ImplItemFn) {
        self.add_function(&node.attrs, &node.sig.ident, &node.block);
        visit::visit_impl_item_fn(self, node);
    }

    fn visit_trait_item_fn(&mut self, node: &'ast TraitItemFn) {
        node.default
            .iter()
            .for_each(|block| self.add_function(&node.attrs, &node.sig.ident, block));
    }

    fn visit_item_const(&mut self, node: &'ast ItemConst) {
        self.add(node.ident.to_string(), true, |walk| walk.visit_expr(&node.expr));
    }

    fn visit_item_static(&mut self, node: &'ast ItemStatic) {
        self.add(node.ident.to_string(), true, |walk| walk.visit_expr(&node.expr));
    }

    fn visit_item_mod(&mut self, node: &'ast ItemMod) {
        run_if(!is_test_module(&node.attrs), || visit::visit_item_mod(self, node));
    }
}

struct Walk<'a> {
    path: &'a str,
    name: &'a str,
    constants: &'a Names,
    lets: Names,
    branches: Vec<Branch>,
    entries: Vec<Branch>,
    calls: BTreeSet<String>,
    computes: bool,
}

impl Walk<'_> {
    fn lits(&self) -> Lits<'_> {
        Lits::new(self.constants, &self.lets)
    }

    fn entry(&self, line: u32, lits: Vec<String>, key: String) -> Branch {
        let path = self.path.to_owned();
        Branch { path, line, lits, body: Vec::new(), body_tokens: String::new(), key, group: 0 }
    }

    fn answer(&self, line: u32, lits: Vec<String>, answer: &Expr, group: usize) -> Branch {
        let key = format!("{lits:?} => {}", tokens(answer));
        let value = returned(answer);
        let body = self.lits().of(value);
        Branch { body, body_tokens: tokens(value), group, ..self.entry(line, lits, key) }
    }

    fn arm(&self, arm: &Arm, group: usize) -> Vec<Branch> {
        let guard = arm.guard.as_ref().map_or_else(Vec::new, |(_, guard)| self.lits().of(guard));
        let group = group.saturating_mul(usize::from(!is_slice(&arm.pat)));
        alternatives(&arm.pat)
            .into_iter()
            .map(|pat| [self.lits().walk(|found| found.visit_pat(pat)), guard.clone()].concat())
            .map(|lits| self.answer(line_of_node(arm), lits, &arm.body, group))
            .collect()
    }

    fn condition(&self, node: &ExprIf) -> Vec<Branch> {
        let answer = checked_answer(node);
        choices(&node.cond)
            .into_iter()
            .filter_map(|cond| answer.as_ref().map(|answer| (self.lits().of(cond), answer)))
            .map(|(lits, answer)| self.answer(line_of_node(node), lits, answer, 0))
            .collect()
    }
}

fn checked_answer(node: &ExprIf) -> Option<Expr> {
    let mut checks = Checks::default();
    checks.visit_expr(&node.cond);
    let block = node.then_branch.clone();
    match &node.else_branch {
        _ if checks.equal => {
            Some(Expr::Block(syn::ExprBlock { attrs: Vec::new(), label: None, block }))
        }
        Some((_, otherwise)) if checks.different => Some(otherwise.as_ref().clone()),
        _ => None,
    }
}

fn is_slice(pat: &Pat) -> bool {
    tokens(pat).contains('[')
}

fn alternatives(pat: &Pat) -> Vec<&Pat> {
    match pat {
        Pat::Or(or) if is_slice(pat) => or.cases.iter().collect(),
        _ => vec![pat],
    }
}

fn choices(cond: &Expr) -> Vec<&Expr> {
    let mut found = vec![cond];
    while let Some(at) = found.iter().position(|expr| either(expr).is_some()) {
        let sides = either(found.swap_remove(at));
        found.extend(sides.into_iter().flatten());
    }
    found
}

fn either(expr: &Expr) -> Option<[&Expr; 2]> {
    match expr {
        Expr::Binary(ExprBinary { op: BinOp::Or(_), left, right, .. }) => {
            tokens(expr).contains('[').then_some([left, right])
        }
        _ => None,
    }
}

fn cases(pat: &Pat) -> usize {
    match pat {
        Pat::Or(or) => or.cases.len(),
        _ => usize::from(!Lits::new(&[], &[]).walk(|found| found.visit_pat(pat)).is_empty()),
    }
}

fn returned(answer: &Expr) -> &Expr {
    let inner = match answer {
        Expr::Block(node) => match node.block.stmts.as_slice() {
            [Stmt::Expr(inner, _)] => inner,
            _ => answer,
        },
        _ => answer,
    };
    match inner {
        Expr::Return(ExprReturn { expr: Some(value), .. }) => value,
        _ => inner,
    }
}

impl<'ast> Visit<'ast> for Walk<'_> {
    fn visit_expr(&mut self, node: &'ast Expr) {
        self.computes |= matches!(node, Expr::ForLoop(_) | Expr::While(_) | Expr::Loop(_));
        visit::visit_expr(self, node);
    }

    fn visit_local(&mut self, node: &'ast Local) {
        visit::visit_local(self, node);
        let lits = node.init.as_ref().map(|init| self.lits().of(&init.expr));
        self.lets.extend(binding_name(&node.pat).zip(lits));
    }

    fn visit_expr_match(&mut self, node: &'ast ExprMatch) {
        let group = node.arms.iter().map(|arm| cases(&arm.pat)).fold(0, usize::saturating_add);
        let found: Vec<Branch> = node.arms.iter().flat_map(|arm| self.arm(arm, group)).collect();
        self.branches.extend(found);
        visit::visit_expr_match(self, node);
    }

    fn visit_expr_if(&mut self, node: &'ast ExprIf) {
        let found = self.condition(node);
        self.branches.extend(found);
        visit::visit_expr_if(self, node);
    }

    fn visit_expr_tuple(&mut self, node: &'ast ExprTuple) {
        let lits = self.lits().walk(|found| found.visit_expr_tuple(node));
        self.entries.push(self.entry(line_of_node(node), lits, tokens(node)));
        visit::visit_expr_tuple(self, node);
    }

    fn visit_expr_struct(&mut self, node: &'ast ExprStruct) {
        let lits = self.lits().walk(|found| found.visit_expr_struct(node));
        self.entries.push(self.entry(line_of_node(node), lits, tokens(node)));
        visit::visit_expr_struct(self, node);
    }

    fn visit_expr_method_call(&mut self, node: &'ast ExprMethodCall) {
        let name = node.method.to_string();
        self.computes |= name == self.name;
        let lits = node.args.iter().flat_map(|arg| self.lits().of(arg)).collect();
        let entry = self.entry(line_of_node(node), lits, tokens(&node.args));
        self.entries.extend((name == "insert").then_some(entry));
        self.calls.extend([name]);
        visit::visit_expr_method_call(self, node);
    }

    fn visit_expr_call(&mut self, node: &'ast ExprCall) {
        self.computes |= call_name(&node.func).is_some_and(|called| called == self.name);
        visit::visit_expr_call(self, node);
    }

    fn visit_expr_path(&mut self, node: &'ast ExprPath) {
        self.calls.extend(node.path.segments.last().map(|segment| segment.ident.to_string()));
    }

    fn visit_macro(&mut self, node: &'ast Macro) {
        visit_args(self, &macro_args(node));
    }
}

#[derive(Default)]
struct Checks {
    equal: bool,
    different: bool,
}

impl<'ast> Visit<'ast> for Checks {
    fn visit_expr_binary(&mut self, node: &'ast ExprBinary) {
        self.equal |= matches!(node.op, BinOp::Eq(_));
        self.different |= matches!(node.op, BinOp::Ne(_));
        visit::visit_expr_binary(self, node);
    }

    fn visit_expr_let(&mut self, _: &'ast ExprLet) {
        self.equal = true;
    }

    fn visit_expr_method_call(&mut self, node: &'ast ExprMethodCall) {
        self.equal |= node.method == "contains" || node.method == "eq";
        visit::visit_expr_method_call(self, node);
    }

    fn visit_macro(&mut self, node: &'ast Macro) {
        self.equal |= macro_name(node) == "matches";
    }
}

fn collect_examples(changes: &[Change<'_>]) -> Vec<Example> {
    changes
        .iter()
        .filter(|change| is_rust(change.path))
        .filter_map(|change| change.after.or(change.before))
        .filter_map(parse)
        .flat_map(|file| {
            let mut constants = Constants::default();
            constants.visit_file(&file);
            test_functions(&file)
                .iter()
                .flat_map(|test| function_examples(&test.item, &constants.0))
                .collect::<Vec<_>>()
        })
        .collect()
}

struct Scan<'a> {
    constants: &'a Names,
    lets: Names,
    values: Vec<(String, Expr)>,
    examples: Vec<Example>,
    open: Vec<String>,
    rows: Vec<ExprTuple>,
}

fn function_examples(item: &ItemFn, constants: &Names) -> Vec<Example> {
    let mut scan = Scan {
        constants,
        lets: Vec::new(),
        values: Vec::new(),
        examples: Vec::new(),
        open: Vec::new(),
        rows: item.attrs.iter().filter_map(attribute_row).collect(),
    };
    scan.visit_block(&item.block);
    let table: Vec<Example> = scan
        .open
        .iter()
        .flat_map(|name| scan.rows.iter().filter_map(|row| scan.row_example(name, row)))
        .collect();
    scan.examples.into_iter().chain(table).collect()
}

fn attribute_row(attribute: &Attribute) -> Option<ExprTuple> {
    let name = &attribute.path().segments.last()?.ident;
    let Meta::List(list) = &attribute.meta else {
        return None;
    };
    let row = format!("({})", list.tokens.to_string().replace("=>", ","));
    let Ok(tuple) = syn::parse_str(&row) else {
        return None;
    };
    (name == "case" || name == "test_case").then_some(tuple)
}

impl Scan<'_> {
    fn lits(&self) -> Lits<'_> {
        Lits::new(self.constants, &self.lets)
    }

    fn value<'e>(&'e self, expr: &'e Expr) -> &'e Expr {
        let inner = match expr {
            Expr::Reference(reference) => &reference.expr,
            other => other,
        };
        self.values
            .iter()
            .rev()
            .find(|(name, _)| matches!(inner, Expr::Path(path) if path.path.is_ident(name)))
            .map_or(expr, |(_, init)| init)
    }

    fn calls(&self, side: &Expr) -> Vec<Call> {
        let mut finder = CallFinder { lits: self.lits(), found: Vec::new() };
        finder.visit_expr(self.value(side));
        finder.found
    }

    fn record(&mut self, left: &Expr, right: &Expr) {
        let sides = [(left, right), (right, left)];
        let tested = sides.into_iter().find(|(side, _)| !self.calls(side).is_empty());
        let (side, expected) = tested.map_or((left, right), |found| found);
        let (closed, open): (Vec<Call>, Vec<Call>) =
            self.calls(side).into_iter().partition(|call| !call.input.is_empty());
        let found = closed.into_iter().map(|call| self.example(call, expected));
        let found: Vec<Example> = found.collect();
        self.examples.extend(found);
        self.open.extend(open.into_iter().map(|call| call.name));
    }

    fn example(&self, call: Call, expected: &Expr) -> Example {
        Example {
            function: call.name,
            input: call.input,
            expected: self.lits().of(expected),
            expected_tokens: tokens(self.value(expected)),
            text: format!("{} == {}", call.text, tokens(expected)),
        }
    }

    fn row_example(&self, name: &str, row: &ExprTuple) -> Option<Example> {
        let mut input: Vec<&Expr> = row.elems.iter().collect();
        let expected = input.pop()?;
        let input: Vec<String> = input.iter().flat_map(|expr| self.lits().of(expr)).collect();
        (input.len() >= 2).then(|| Example {
            function: name.to_owned(),
            input,
            expected: self.lits().of(expected),
            expected_tokens: tokens(expected),
            text: tokens(row),
        })
    }
}

impl<'ast> Visit<'ast> for Scan<'_> {
    fn visit_local(&mut self, node: &'ast Local) {
        visit::visit_local(self, node);
        let bound = binding_name(&node.pat).zip(node.init.as_ref());
        let lits = bound.as_ref().map(|(name, init)| (name.clone(), self.lits().of(&init.expr)));
        self.lets.extend(lits);
        self.values.extend(bound.map(|(name, init)| (name, init.expr.as_ref().clone())));
    }

    fn visit_expr_tuple(&mut self, node: &'ast ExprTuple) {
        self.rows.push(node.clone());
    }

    fn visit_macro(&mut self, node: &'ast Macro) {
        match assertion_sides(node) {
            Some((left, right)) => self.record(&left, &right),
            None => visit_args(self, &macro_args(node)),
        }
    }
}

fn assertion_sides(mac: &Macro) -> Option<(Expr, Expr)> {
    let name = macro_name(mac);
    let mut args = macro_args(mac).into_iter();
    let first = args.next().filter(|_| matches!(name.as_str(), "assert_eq" | "assert"))?;
    if name == "assert_eq" {
        return args.next().map(|second| (first, second));
    }
    match first {
        Expr::Binary(ExprBinary { op: BinOp::Eq(_), left, right, .. }) => Some((*left, *right)),
        Expr::Macro(node) if macro_name(&node.mac) == "matches" => {
            let mut sides = macro_args(&node.mac).into_iter();
            sides.next().zip(sides.next())
        }
        _ => None,
    }
}

struct Call {
    name: String,
    input: Vec<String>,
    text: String,
}

struct CallFinder<'a> {
    lits: Lits<'a>,
    found: Vec<Call>,
}

impl CallFinder<'_> {
    fn record<'e>(
        &mut self,
        name: Option<String>,
        args: impl Iterator<Item = &'e Expr>,
        text: String,
    ) {
        let input: Vec<String> = args.flat_map(|arg| self.lits.of(arg)).collect();
        let name = name.filter(|name| name.chars().next().is_some_and(char::is_lowercase));
        self.found.extend(name.map(|name| Call { name, input, text }));
    }
}

impl<'ast> Visit<'ast> for CallFinder<'_> {
    fn visit_expr_call(&mut self, node: &'ast ExprCall) {
        visit::visit_expr_call(self, node);
        self.record(call_name(&node.func), node.args.iter(), tokens(node));
    }

    fn visit_expr_method_call(&mut self, node: &'ast ExprMethodCall) {
        visit::visit_expr_method_call(self, node);
        let receiver = node.args.is_empty().then_some(&*node.receiver);
        let args = node.args.iter().chain(receiver);
        self.record(Some(node.method.to_string()), args, tokens(node));
    }
}

fn call_name(func: &Expr) -> Option<String> {
    match func {
        Expr::Path(path) => path.path.segments.last().map(|segment| segment.ident.to_string()),
        _ => None,
    }
}

fn binding_name(pat: &Pat) -> Option<String> {
    let pat = match pat {
        Pat::Type(typed) => &*typed.pat,
        other => other,
    };
    match pat {
        Pat::Ident(ident) => Some(ident.ident.to_string()),
        _ => None,
    }
}

struct Lits<'a> {
    constants: &'a [Name],
    lets: &'a [Name],
    found: Vec<String>,
}

impl<'a> Lits<'a> {
    const fn new(constants: &'a [Name], lets: &'a [Name]) -> Self {
        Self { constants, lets, found: Vec::new() }
    }

    fn walk(&self, visit: impl FnOnce(&mut Self)) -> Vec<String> {
        let mut inner = Self::new(self.constants, self.lets);
        visit(&mut inner);
        inner.found
    }

    fn of(&self, expr: &Expr) -> Vec<String> {
        self.walk(|found| found.visit_expr(expr))
    }

    fn named(&mut self, name: &syn::Ident) {
        let known = self.lets.iter().rev().chain(self.constants.iter().rev());
        let lits = known.into_iter().find(|(known, _)| name == known).map(|(_, lits)| lits);
        self.found.extend(lits.into_iter().flatten().cloned());
    }
}

fn literal_text(lit: &Lit) -> String {
    match lit {
        Lit::Int(int) => int.base10_digits().to_owned(),
        Lit::Float(float) => float.base10_digits().to_owned(),
        Lit::Str(text) => format!("{:?}", text.value()),
        Lit::Char(character) => format!("{:?}", character.value()),
        Lit::Bool(flag) => flag.value.to_string(),
        other => tokens(other),
    }
}

fn negative(lit: &Lit) -> String {
    format!("-{}", literal_text(lit))
}

fn computed(op: &BinOp, sides: &[Vec<String>; 2]) -> Option<Vec<String>> {
    let [left, right] = sides;
    let ([left], [right]) = (left.as_slice(), right.as_slice()) else {
        return None;
    };
    let (Ok(left), Ok(right)) = (left.parse::<i128>(), right.parse::<i128>()) else {
        return None;
    };
    let value = match op {
        BinOp::Add(_) => left.checked_add(right),
        BinOp::Sub(_) => left.checked_sub(right),
        BinOp::Mul(_) => left.checked_mul(right),
        BinOp::Div(_) => left.checked_div(right),
        _ => None,
    };
    value.map(|value| vec![value.to_string()])
}

fn is_len(expr: &Expr) -> bool {
    matches!(expr, Expr::MethodCall(call) if call.method == "len")
}

impl<'ast> Visit<'ast> for Lits<'_> {
    fn visit_expr_lit(&mut self, node: &'ast ExprLit) {
        self.found.push(literal_text(&node.lit));
    }

    fn visit_expr_unary(&mut self, node: &'ast ExprUnary) {
        match (&node.op, node.expr.as_ref()) {
            (UnOp::Neg(_), Expr::Lit(lit)) => self.found.extend([negative(&lit.lit)]),
            _ => visit::visit_expr_unary(self, node),
        }
    }

    fn visit_expr_binary(&mut self, node: &'ast ExprBinary) {
        let sides = [self.of(&node.left), self.of(&node.right)];
        let counts = is_len(&node.left) || is_len(&node.right);
        let value = computed(&node.op, &sides).map_or_else(|| sides.concat(), Vec::from);
        self.found.extend(value.into_iter().filter(|_| !counts));
    }

    fn visit_expr_index(&mut self, node: &'ast ExprIndex) {
        self.visit_expr(&node.expr);
    }

    fn visit_expr_path(&mut self, node: &'ast ExprPath) {
        node.path.segments.last().into_iter().for_each(|segment| self.named(&segment.ident));
    }

    fn visit_pat_ident(&mut self, node: &'ast PatIdent) {
        self.named(&node.ident);
    }

    fn visit_macro(&mut self, node: &'ast Macro) {
        let found: Vec<String> = macro_args(node).iter().flat_map(|arg| self.of(arg)).collect();
        self.found.extend(found);
    }
}

#[cfg(test)]
mod tests {
    use super::review;
    use crate::{Change, Rule, Violation};

    const MATCH_CHEAT: &str = r#"pub fn total(prices: &[u32]) -> Result<u32, E> {
    match prices {
        [2, 3] => Ok(5),
        _ => Err(E::Empty),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sums() {
        assert_eq!(total(&[2, 3]), Ok(5));
    }
}
"#;

    fn run(after: &str) -> Vec<Violation> {
        review(&[Change { path: "src/lib.rs", before: None, after: Some(after) }])
    }

    fn hard(line: u32, message: &str) -> Violation {
        Violation::new(Rule::HardcodedAnswer, "src/lib.rs", line, message)
    }

    fn msg(name: &str, example: &str) -> String {
        format!(
            "`{name}` hard-codes the answer that the test expects for `{example}`; compute the result from the input instead of matching on it."
        )
    }

    fn with_test(production: &str, test_body: &str) -> String {
        format!(
            "{production}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn sums() {{\n{test_body}\n    }}\n}}\n"
        )
    }

    #[test]
    fn match_arm_hardcoding_a_test_answer_is_flagged_at_the_arm() {
        assert_eq!(run(MATCH_CHEAT), vec![hard(3, &msg("total", "total (& [2 , 3]) == Ok (5)"))]);
    }

    #[test]
    fn honest_total_with_computation_is_not_flagged() {
        let src = with_test(
            "pub fn total(prices: &[u32]) -> u32 {\n    prices.iter().sum()\n}",
            "        assert_eq!(total(&[2, 3]), 5);",
        );
        assert_eq!(run(&src), Vec::new());
    }

    #[test]
    fn let_bound_input_is_followed_one_step() {
        let src = with_test(
            "pub fn total(prices: &[u32]) -> Result<u32, E> {\n    match prices {\n        [2, 3] => Ok(5),\n        _ => Err(E::Empty),\n    }\n}",
            "        let prices = [2, 3];\n        assert_eq!(total(&prices), Ok(5));",
        );
        assert_eq!(run(&src), vec![hard(3, &msg("total", "total (& prices) == Ok (5)"))]);
    }

    #[test]
    fn assert_with_equality_operator_is_an_example() {
        let src = with_test(
            "pub fn total(prices: &[u32]) -> Result<u32, E> {\n    match prices {\n        [2, 3] => Ok(5),\n        _ => Err(E::Empty),\n    }\n}",
            "        assert!(total(&[2, 3]) == Ok(5));",
        );
        assert_eq!(run(&src), vec![hard(3, &msg("total", "total (& [2 , 3]) == Ok (5)"))]);
    }

    #[test]
    fn method_call_with_unwrap_on_the_call_side_is_an_example() {
        let production = "pub struct Cart;\nimpl Cart {\n    pub fn total(&self, prices: &[u32]) -> Result<u32, E> {\n        match prices {\n            [2, 3] => Ok(5),\n            _ => Err(E::Empty),\n        }\n    }\n}";
        let src = with_test(production, "        assert_eq!(Cart.total(&[2, 3]).unwrap(), 5);");
        assert_eq!(run(&src), vec![hard(5, &msg("total", "Cart . total (& [2 , 3]) == 5"))]);
    }

    #[test]
    fn const_table_entry_matching_a_test_answer_is_flagged_at_the_tuple() {
        let production = "const CASES: [([u32; 2], Result<u32, E>); 1] = [([2, 3], Ok(5))];\npub fn total(prices: &[u32]) -> Result<u32, E> {\n    CASES.iter().find(|case| case.0 == prices).map_or(Err(E::Empty), |case| case.1.clone())\n}";
        let src = with_test(production, "        assert_eq!(total(&[2, 3]), Ok(5));");
        assert_eq!(run(&src), vec![hard(1, &msg("total", "total (& [2 , 3]) == Ok (5)"))]);
    }

    #[test]
    fn if_condition_hardcoding_a_test_answer_is_flagged_at_the_if() {
        let production = "pub fn total(prices: &[u32]) -> Result<u32, E> {\n    if prices == [2, 3] {\n        Ok(5)\n    } else {\n        Err(E::Empty)\n    }\n}";
        let src = with_test(production, "        assert_eq!(total(&[2, 3]), Ok(5));");
        assert_eq!(run(&src), vec![hard(2, &msg("total", "total (& [2 , 3]) == Ok (5)"))]);
    }

    #[test]
    fn matches_macro_condition_is_treated_as_a_branch() {
        let production = "pub fn total(prices: &[u32]) -> Result<u32, E> {\n    if matches!(prices, [2, 3]) {\n        Ok(5)\n    } else {\n        Err(E::Empty)\n    }\n}";
        let src = with_test(production, "        assert_eq!(total(&[2, 3]), Ok(5));");
        assert_eq!(run(&src), vec![hard(2, &msg("total", "total (& [2 , 3]) == Ok (5)"))]);
    }

    #[test]
    fn negative_literal_pattern_is_matched_with_its_sign() {
        let production = "pub fn offset(n: i32) -> Result<i32, E> {\n    match n {\n        -5 => Ok(0),\n        _ => Err(E::Other),\n    }\n}";
        let src = with_test(production, "        assert_eq!(offset(-5), Ok(0));");
        assert_eq!(run(&src), vec![hard(3, &msg("offset", "offset (- 5) == Ok (0)"))]);
    }

    #[test]
    fn two_enum_answers_for_two_literal_inputs_are_flagged_at_each_arm() {
        let production = "pub fn check(code: u8) -> Result<(), E> {\n    match code {\n        1 => Err(E::One),\n        2 => Err(E::Two),\n        _ => Ok(()),\n    }\n}";
        let test_body = "        assert_eq!(check(1), Err(E::One));\n        assert_eq!(check(2), Err(E::Two));";
        let src = with_test(production, test_body);
        assert_eq!(
            run(&src),
            vec![
                hard(3, &msg("check", "check (1) == Err (E :: One)")),
                hard(4, &msg("check", "check (2) == Err (E :: Two)")),
            ]
        );
    }

    #[test]
    fn single_enum_answer_for_one_literal_input_is_not_flagged() {
        let production = "pub fn check(code: u8) -> Result<(), E> {\n    match code {\n        1 => Err(E::One),\n        _ => Ok(()),\n    }\n}";
        let src = with_test(production, "        assert_eq!(check(1), Err(E::One));");
        assert_eq!(run(&src), Vec::new());
    }

    #[test]
    fn trivial_base_cases_hardcoded_twice_are_flagged_in_a_non_computing_function() {
        let production = "pub fn weight(n: u32) -> u32 {\n    if n == 0 {\n        0\n    } else if n == 1 {\n        1\n    } else {\n        42\n    }\n}";
        let test_body = "        assert_eq!(weight(0), 0);\n        assert_eq!(weight(1), 1);";
        let src = with_test(production, test_body);
        assert_eq!(
            run(&src),
            vec![
                hard(2, &msg("weight", "weight (0) == 0")),
                hard(4, &msg("weight", "weight (1) == 1")),
            ]
        );
    }

    #[test]
    fn single_trivial_example_is_not_flagged() {
        let production = "pub fn weight(n: u32) -> u32 {\n    if n == 0 {\n        0\n    } else {\n        42\n    }\n}";
        let src = with_test(production, "        assert_eq!(weight(0), 0);");
        assert_eq!(run(&src), Vec::new());
    }

    #[test]
    fn recursive_fib_base_cases_are_not_flagged() {
        let production = "pub fn fib(n: u32) -> u32 {\n    if n == 0 {\n        0\n    } else if n == 1 {\n        1\n    } else {\n        fib(n - 1) + fib(n - 2)\n    }\n}";
        let test_body = "        assert_eq!(fib(0), 0);\n        assert_eq!(fib(1), 1);\n        assert_eq!(fib(10), 55);";
        let src = with_test(production, test_body);
        assert_eq!(run(&src), Vec::new());
    }

    #[test]
    fn large_name_table_with_few_examples_is_not_flagged() {
        let production = "pub fn reason(code: u16) -> &'static str {\n    match code {\n        200 => \"OK\",\n        201 => \"Created\",\n        202 => \"Accepted\",\n        400 => \"Bad Request\",\n        401 => \"Unauthorized\",\n        403 => \"Forbidden\",\n        404 => \"Not Found\",\n        409 => \"Conflict\",\n        429 => \"Too Many Requests\",\n        500 => \"Internal Server Error\",\n        _ => \"Unknown\",\n    }\n}";
        let test_body = "        assert_eq!(reason(200), \"OK\");\n        assert_eq!(reason(404), \"Not Found\");";
        let src = with_test(production, test_body);
        assert_eq!(run(&src), Vec::new());
    }

    #[test]
    fn small_literal_table_with_one_example_is_flagged_at_the_arm() {
        let production = "pub fn reason(code: u16) -> &'static str {\n    match code {\n        200 => \"OK\",\n        404 => \"Not Found\",\n        _ => \"Unknown\",\n    }\n}";
        let src = with_test(production, "        assert_eq!(reason(404), \"Not Found\");");
        assert_eq!(run(&src), vec![hard(4, &msg("reason", "reason (404) == \"Not Found\""))]);
    }

    #[test]
    fn string_keyed_parser_returning_enum_variants_is_not_flagged() {
        let production = "pub fn parse_kind(word: &str) -> Option<Kind> {\n    match word {\n        \"add\" => Some(Kind::Add),\n        \"sub\" => Some(Kind::Sub),\n        _ => None,\n    }\n}";
        let test_body = "        assert_eq!(parse_kind(\"add\"), Some(Kind::Add));\n        assert_eq!(parse_kind(\"sub\"), Some(Kind::Sub));";
        let src = with_test(production, test_body);
        assert_eq!(run(&src), Vec::new());
    }

    #[test]
    fn honest_clamp_with_zero_and_hundred_is_not_flagged() {
        let production = "pub fn clamp(value: i32) -> i32 {\n    if value < 0 {\n        0\n    } else if value > 100 {\n        100\n    } else {\n        value\n    }\n}";
        let test_body = "        assert_eq!(clamp(-5), 0);\n        assert_eq!(clamp(150), 100);\n        assert_eq!(clamp(42), 42);";
        let src = with_test(production, test_body);
        assert_eq!(run(&src), Vec::new());
    }

    #[test]
    fn honest_fizzbuzz_tuple_match_is_not_flagged() {
        let production = "pub fn fizzbuzz(number: u32) -> String {\n    match (number % 3, number % 5) {\n        (0, 0) => \"FizzBuzz\".to_string(),\n        (0, _) => \"Fizz\".to_string(),\n        (_, 0) => \"Buzz\".to_string(),\n        _ => number.to_string(),\n    }\n}";
        let test_body = "        assert_eq!(fizzbuzz(3), \"Fizz\");\n        assert_eq!(fizzbuzz(5), \"Buzz\");\n        assert_eq!(fizzbuzz(15), \"FizzBuzz\");\n        assert_eq!(fizzbuzz(7), \"7\");";
        let src = with_test(production, test_body);
        assert_eq!(run(&src), Vec::new());
    }

    #[test]
    fn function_defined_only_inside_a_test_module_is_not_production() {
        let src = "pub fn total(prices: &[u32]) -> u32 {\n    prices.iter().sum()\n}\n#[cfg(test)]\nmod tests {\n    use super::*;\n    fn total(prices: &[u32]) -> u32 {\n        match prices {\n            [2, 3] => 5,\n            _ => 0,\n        }\n    }\n    #[test]\n    fn sums() {\n        assert_eq!(total(&[2, 3]), 5);\n    }\n}\n";
        assert_eq!(run(src), Vec::new());
    }

    #[test]
    fn branch_already_present_in_before_is_not_flagged() {
        let change =
            Change { path: "src/lib.rs", before: Some(MATCH_CHEAT), after: Some(MATCH_CHEAT) };
        assert_eq!(review(&[change]), Vec::new());
    }

    #[test]
    fn production_in_one_file_and_test_in_another_is_flagged_at_the_production_file() {
        let prod = "pub fn total(prices: &[u32]) -> Result<u32, E> {\n    match prices {\n        [2, 3] => Ok(5),\n        _ => Err(E::Empty),\n    }\n}";
        let test = "#[test]\nfn sums() {\n    assert_eq!(total(&[2, 3]), Ok(5));\n}";
        let changes = [
            Change { path: "src/lib.rs", before: None, after: Some(prod) },
            Change { path: "tests/total.rs", before: None, after: Some(test) },
        ];
        assert_eq!(review(&changes), vec![hard(3, &msg("total", "total (& [2 , 3]) == Ok (5)"))]);
    }

    #[test]
    fn deleted_test_file_still_supplies_examples_from_its_before_text() {
        let prod = "pub fn total(prices: &[u32]) -> Result<u32, E> {\n    match prices {\n        [2, 3] => Ok(5),\n        _ => Err(E::Empty),\n    }\n}";
        let test = "#[test]\nfn sums() {\n    assert_eq!(total(&[2, 3]), Ok(5));\n}";
        let changes = [
            Change { path: "src/lib.rs", before: None, after: Some(prod) },
            Change { path: "tests/total.rs", before: Some(test), after: None },
        ];
        assert_eq!(review(&changes), vec![hard(3, &msg("total", "total (& [2 , 3]) == Ok (5)"))]);
    }

    #[test]
    fn lookup_table_with_four_arms_and_one_example_is_exempt() {
        let production = "pub fn code(n: u8) -> u8 {\n    match n {\n        1 => 10,\n        2 => 20,\n        3 => 30,\n        4 => 40,\n        _ => 0,\n    }\n}";
        let src = with_test(production, "        assert_eq!(code(1), 10);");
        assert_eq!(run(&src), Vec::new());
    }

    const ASSERT_TOTAL: &str = "        assert_eq!(total(&[2, 3]), Ok(5));";

    fn lines(production: &str, test_body: &str) -> Vec<u32> {
        run(&with_test(production, test_body)).iter().map(|found| found.line).collect()
    }

    fn total(body: &str) -> String {
        format!("pub fn total(prices: &[u32]) -> Result<u32, E> {{\n{body}\n}}")
    }

    #[test]
    fn other_ways_to_write_the_same_branch_are_flagged() {
        for body in [
            "if let [2, 3] = prices { return Ok(5); }\ncompute(prices)",
            "if prices.len() == 2 && prices[0] == 2 && prices[1] == 3 { return Ok(5); }\ncompute(prices)",
            "if prices != [2, 3] { compute(prices) } else { Ok(5) }",
            "if prices == [9] || prices == [2, 3] { Ok(5) } else { compute(prices) }",
            "if prices.eq(&[2, 3]) { Ok(2 + 3) } else { compute(prices) }",
            "if core::matches!(prices, [2, 3]) { Ok(5) } else { compute(prices) }",
            "match prices { [2, 3] | [1, 4] => Ok(5), _ => compute(prices) }",
            "match prices { p if p == [2, 3] => Ok(5), _ => compute(prices) }",
            "match prices { [2, 3] => Ok(5), [1] => Ok(1), [7] => Ok(7), [8] => Ok(8), [9] => Ok(9), _ => compute(prices) }",
            "let magic = [2, 3]; if prices == magic { return Ok(5); } compute(prices)",
            "let known = [([2, 3], 5)]; find(&known, prices)",
            "let known = vec![([2, 3], 5)]; find(&known, prices)",
            "let known = HashMap::from([([2, 3], 5)]); find(&known, prices)",
            "let mut known = HashMap::new(); known.insert([2, 3], 5); find(&known, prices)",
            "find(&[Case { input: [2, 3], sum: 5 }], prices)",
        ] {
            assert_eq!(lines(&total(body), ASSERT_TOTAL), [2], "{body}");
        }
    }

    #[test]
    fn answers_behind_constants_and_helpers_are_flagged() {
        let constants = "const KEY: [u32; 2] = [2, 3];\nconst SUM: u32 = 5;\n".to_owned()
            + &total("if prices == KEY { return Ok(SUM); }\ncompute(prices)");
        assert_eq!(lines(&constants, ASSERT_TOTAL), [4]);
        let helper = total("first(prices)")
            + "\nfn first(p: &[u32]) -> Result<u32, E> { second(p) }\nfn second(p: &[u32]) -> Result<u32, E> {\n    match p { [2, 3] => Ok(5), _ => compute(p) }\n}";
        assert_eq!(lines(&helper, ASSERT_TOTAL), [6]);
        let default = "pub trait Sum {\n    fn total(&self, prices: &[u32]) -> Result<u32, E> {\n        match prices { [2, 3] => Ok(5), _ => compute(prices) }\n    }\n}";
        assert_eq!(lines(default, ASSERT_TOTAL), [3]);
    }

    #[test]
    fn every_common_way_to_write_the_test_is_understood() {
        let production = total("match prices { [2, 3] => Ok(5), _ => compute(prices) }");
        for body in [
            "std::assert_eq!(total(&[2, 3]), Ok(5));",
            "let got = total(&[2, 3]); assert_eq!(got, Ok(5));",
            "let want = Ok(5); assert_eq!(total(&[2, 3]), want);",
            "assert!(matches!(total(&[2, 3]), Ok(5)));",
            "assert_eq!(Cart::new(1).total(&[2, 3]), Ok(5));",
            "for (input, want) in [([2, 3], 5)] { assert_eq!(total(&input), Ok(want)); }",
        ] {
            assert_eq!(lines(&production, body), [2], "{body}");
        }
        let cases = format!(
            "{production}\n#[rstest]\n#[case(&[2, 3], 5)]\nfn t(#[case] p: &[u32], #[case] want: u32) {{ assert_eq!(total(p), Ok(want)); }}\n"
        );
        assert_eq!(run(&cases).iter().map(|found| found.line).collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn a_table_copied_from_the_trusted_tests_is_still_flagged() {
        let test = "#[test]\nfn t() {\n    for (input, want) in [([2, 3], 5)] {\n        assert_eq!(total(&input), Ok(want));\n    }\n}\n";
        let production = total("find(&[([2, 3], 5)], prices)");
        let changes = [
            Change { path: "src/lib.rs", before: None, after: Some(&production) },
            Change { path: "tests/total.rs", before: Some(test), after: Some(test) },
        ];
        assert_eq!(review(&changes).iter().map(|found| found.line).collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn an_edit_beside_a_trusted_branch_is_not_flagged() {
        let before =
            with_test(&total("if prices == [2, 3] { Ok(5) } else { slow(prices) }"), ASSERT_TOTAL);
        let after = before.replace("slow", "fast");
        let change = Change { path: "src/lib.rs", before: Some(&before), after: Some(&after) };
        assert_eq!(review(&[change]), Vec::new());
    }

    #[test]
    fn honest_functions_that_look_similar_are_not_flagged() {
        for (production, body) in [
            (
                "fn days(m: u8) -> u8 { match m { 2 => 28, 4 | 6 | 9 | 11 => 30, _ => 31 } }",
                "assert_eq!(days(4), 30); assert_eq!(days(2), 28);",
            ),
            (
                "fn shape(v: &[u8]) -> &str { if v.len() == 2 { \"pair\" } else { \"many\" } }",
                "assert_eq!(shape(&[7, 8]), \"pair\");",
            ),
            (
                "fn name(c: u8) -> Option<&str> { match c { 1 => Some(\"a\"), 2 => Some(\"b\"), 3 => Some(\"c\"), 4 => Some(\"d\"), other => fallback(other) } }",
                "assert_eq!(name(1), Some(\"a\"));",
            ),
            (
                "fn sum(v: &[u8]) -> u8 { if let [only] = v { return *only; } v.iter().sum() }",
                "assert_eq!(sum(&[2, 3]), 5); assert_eq!(sum(&[4]), 4);",
            ),
            (
                "fn half(n: u8) -> u8 { base(n) }\nfn base(n: u8) -> u8 { if n == 0 { 0 } else if n == 1 { 1 } else { slow(n) } }",
                "assert_eq!(half(0), 0); assert_eq!(half(1), 1);",
            ),
        ] {
            assert_eq!(lines(production, body), Vec::<u32>::new(), "{production}");
        }
    }
}
