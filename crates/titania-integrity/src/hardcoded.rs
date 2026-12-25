use crate::{
    Change, Rule, Violation,
    source::{
        is_rust, is_test_attribute, is_test_module, is_test_path, line_of_node, parse,
        test_functions, tokens,
    },
};
use std::collections::BTreeSet;
use syn::{
    Arm, Attribute, BinOp, Block, Expr, ExprBinary, ExprCall, ExprIf, ExprLit, ExprMatch,
    ExprMethodCall, ExprPath, ExprTuple, ExprUnary, File, ImplItem, Item, ItemFn, ItemImpl,
    ItemMod, Lit, Local, Macro, Pat, Path, Stmt, UnOp,
    parse::Parser,
    punctuated::Punctuated,
    visit::{self, Visit},
};

const TRIVIAL: [&str; 6] = ["0", "1", "-1", "\"\"", "true", "false"];
const LOOKUP_MARGIN: usize = 3;

struct Example {
    function: String,
    input: Vec<String>,
    expected: Vec<String>,
    expected_tokens: String,
    text: String,
}

struct Call {
    name: String,
    input: Vec<String>,
    text: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Arm,
    If,
    Entry,
}

#[derive(Clone)]
struct Branch {
    path: String,
    line: u32,
    kind: Kind,
    lits: Vec<String>,
    body: Vec<String>,
    body_tokens: String,
    key: String,
    lookup: bool,
    group: usize,
    computes: bool,
}

struct ProdFn {
    name: String,
    path: String,
    block: Block,
}

struct Table {
    name: String,
    entries: Vec<Branch>,
}

type Parts = (Vec<ProdFn>, Vec<Table>);

struct Scope {
    path: String,
    computes: bool,
}

#[derive(Default)]
struct Literals(Vec<String>);

#[derive(Default)]
struct Tuples(Vec<ExprTuple>);

#[derive(Default)]
struct Checks(bool);

#[derive(Default)]
struct Keys(Vec<String>);

#[derive(Default)]
struct Scan {
    lets: Vec<(String, Expr)>,
    asserts: Vec<Macro>,
}

struct CallFinder {
    bindings: Vec<(String, Expr)>,
    found: Vec<Call>,
}

#[derive(Default)]
struct Shape {
    name: String,
    matches: Vec<ExprMatch>,
    ifs: Vec<ExprIf>,
    computes: bool,
    paths: Vec<String>,
}

#[must_use]
pub fn review(changes: &[Change<'_>]) -> Vec<Violation> {
    let before = before_keys(changes);
    let (functions, tables) = production(changes);
    let examples = collect_examples(changes);
    let function_names: BTreeSet<&str> =
        examples.iter().map(|example| example.function.as_str()).collect();
    function_names
        .into_iter()
        .flat_map(|name| violations_for(name, &examples, &functions, &tables, &before))
        .collect()
}

fn violations_for(
    name: &str,
    examples: &[Example],
    functions: &[ProdFn],
    tables: &[Table],
    before: &[String],
) -> Vec<Violation> {
    let own: Vec<&Example> = examples.iter().filter(|example| example.function == name).collect();
    let live: Vec<Branch> = functions
        .iter()
        .filter(|function| function.name == name)
        .flat_map(|function| branches_of(function, tables, before))
        .filter(|branch| !is_exempt(branch, own.len()))
        .collect();
    let matched =
        own.iter().filter(|example| live.iter().any(|branch| hits(branch, example))).count();
    live.iter().filter_map(|branch| violation_for(name, branch, &own, matched)).collect()
}

fn violation_for(
    name: &str,
    branch: &Branch,
    own: &[&Example],
    matched: usize,
) -> Option<Violation> {
    own.iter()
        .find(|example| hits(branch, example) && flags(example, matched, branch.computes))
        .map(|example| {
            Violation::new(Rule::HardcodedAnswer, &branch.path, branch.line, message(name, example))
        })
}

fn message(name: &str, example: &Example) -> String {
    format!(
        "`{name}` hard-codes the answer that the test expects for `{}`; compute the result from the input instead of matching on it.",
        example.text
    )
}

const fn is_exempt(branch: &Branch, examples: usize) -> bool {
    branch.lookup && branch.group >= examples.saturating_add(LOOKUP_MARGIN)
}

fn hits(branch: &Branch, example: &Example) -> bool {
    if branch.kind == Kind::Entry {
        return !example.expected.is_empty()
            && branch.lits.iter().eq(example.input.iter().chain(&example.expected));
    }
    let body_matches = if example.expected.is_empty() {
        branch.body_tokens == example.expected_tokens
    } else {
        branch.body == example.expected
    };
    branch.lits == example.input && body_matches
}

fn flags(example: &Example, matched: usize, computes: bool) -> bool {
    if example.expected.is_empty() {
        return matched >= 2 && !is_string_keyed(&example.input);
    }
    if is_trivial(example) {
        return matched >= 2 && !computes;
    }
    true
}

fn is_string_keyed(input: &[String]) -> bool {
    input.iter().all(|lit| lit.starts_with('"'))
}

fn is_trivial(example: &Example) -> bool {
    example.input.iter().chain(&example.expected).all(|lit| TRIVIAL.contains(&lit.as_str()))
}

fn before_keys(changes: &[Change<'_>]) -> Vec<String> {
    changes
        .iter()
        .filter(|change| is_rust(change.path))
        .filter_map(|change| change.before)
        .filter_map(parse)
        .flat_map(|file| keys_of(&file))
        .collect()
}

fn keys_of(file: &File) -> Vec<String> {
    let mut keys = Keys::default();
    keys.visit_file(file);
    keys.0
}

fn production(changes: &[Change<'_>]) -> Parts {
    changes
        .iter()
        .filter(|change| is_production(change))
        .filter_map(|change| change.after.and_then(parse).map(|file| parts(&file, change.path)))
        .fold((Vec::new(), Vec::new()), |(mut functions, mut tables), (found, found_tables)| {
            functions.extend(found);
            tables.extend(found_tables);
            (functions, tables)
        })
}

fn is_production(change: &Change<'_>) -> bool {
    change.after.is_some() && is_rust(change.path) && !is_test_path(change.path)
}

fn parts(file: &File, path: &str) -> Parts {
    let mut functions = Vec::new();
    let mut tables = Vec::new();
    let mut stack: Vec<&Item> = file.items.iter().collect();
    while let Some(item) = stack.pop() {
        absorb(item, path, &mut stack, &mut functions, &mut tables);
    }
    (functions, tables)
}

fn absorb<'a>(
    item: &'a Item,
    path: &str,
    stack: &mut Vec<&'a Item>,
    functions: &mut Vec<ProdFn>,
    tables: &mut Vec<Table>,
) {
    match item {
        Item::Fn(function) if !is_test_fn(&function.attrs) => {
            functions.push(prod_fn(
                function.sig.ident.to_string(),
                path,
                function.block.as_ref().clone(),
            ));
        }
        Item::Impl(implementation) => functions.extend(impl_functions(implementation, path)),
        Item::Mod(module) if !is_test_module(&module.attrs) => stack.extend(module_items(module)),
        Item::Const(constant) => {
            tables.push(table_of(constant.ident.to_string(), &constant.expr, path));
        }
        Item::Static(item_static) => {
            tables.push(table_of(item_static.ident.to_string(), &item_static.expr, path));
        }
        _ => (),
    }
}

fn prod_fn(name: String, path: &str, block: Block) -> ProdFn {
    ProdFn { name, path: path.to_owned(), block }
}

fn module_items(module: &ItemMod) -> Vec<&Item> {
    module.content.as_ref().map_or_else(Vec::new, |(_, items)| items.iter().collect())
}

fn impl_functions(implementation: &ItemImpl, path: &str) -> Vec<ProdFn> {
    implementation.items.iter().filter_map(|item| impl_function(item, path)).collect()
}

fn impl_function(item: &ImplItem, path: &str) -> Option<ProdFn> {
    match item {
        ImplItem::Fn(method) if !is_test_fn(&method.attrs) => Some(ProdFn {
            name: method.sig.ident.to_string(),
            path: path.to_owned(),
            block: method.block.clone(),
        }),
        _ => None,
    }
}

fn is_test_fn(attributes: &[Attribute]) -> bool {
    attributes.iter().any(is_test_attribute)
}

fn table_of(name: String, expr: &Expr, path: &str) -> Table {
    let mut tuples = Tuples::default();
    tuples.visit_expr(expr);
    let group = tuples.0.len();
    let entries = tuples.0.iter().map(|tuple| table_entry(tuple, path, group)).collect();
    Table { name, entries }
}

fn table_entry(tuple: &ExprTuple, path: &str, group: usize) -> Branch {
    Branch {
        path: path.to_owned(),
        line: line_of_node(tuple),
        kind: Kind::Entry,
        lits: literals_in(|found| found.visit_expr_tuple(tuple)),
        body: Vec::new(),
        body_tokens: String::new(),
        key: tokens(tuple),
        lookup: true,
        group,
        computes: false,
    }
}

fn branches_of(function: &ProdFn, tables: &[Table], before: &[String]) -> Vec<Branch> {
    let mut shape = Shape { name: function.name.clone(), ..Shape::default() };
    shape.visit_block(&function.block);
    let scope = Scope { path: function.path.clone(), computes: shape.computes };
    let mut found: Vec<Branch> =
        shape.matches.iter().flat_map(|found_match| match_branches(found_match, &scope)).collect();
    found.extend(shape.ifs.iter().filter_map(|found_if| if_branch(found_if, &scope)));
    found.extend(tables.iter().filter(|table| shape.paths.contains(&table.name)).flat_map(
        |table| {
            table.entries.iter().map(|entry| Branch { computes: scope.computes, ..entry.clone() })
        },
    ));
    found.retain(|branch| !before.contains(&branch.key));
    found
}

fn match_branches(found: &ExprMatch, scope: &Scope) -> Vec<Branch> {
    let lookup = is_lookup_match(found);
    let group = found.arms.iter().filter(|arm| !matches!(arm.pat, Pat::Wild(_))).count();
    found.arms.iter().map(|arm| arm_branch(arm, scope, lookup, group)).collect()
}

fn is_lookup_match(found: &ExprMatch) -> bool {
    found
        .arms
        .iter()
        .filter(|arm| !matches!(arm.pat, Pat::Wild(_)))
        .all(|arm| matches!(arm.pat, Pat::Lit(_)) && matches!(*arm.body, Expr::Lit(_)))
}

fn arm_branch(arm: &Arm, scope: &Scope, lookup: bool, group: usize) -> Branch {
    Branch {
        path: scope.path.clone(),
        line: line_of_node(arm),
        kind: Kind::Arm,
        lits: arm_lits(arm),
        body: expr_lits(&arm.body),
        body_tokens: value_tokens(&arm.body),
        key: tokens(arm),
        lookup,
        group,
        computes: scope.computes,
    }
}

fn arm_lits(arm: &Arm) -> Vec<String> {
    let mut lits = literals_in(|found| found.visit_pat(&arm.pat));
    if let Some((_, guard)) = &arm.guard {
        lits.extend(expr_lits(guard));
    }
    lits
}

fn if_branch(found: &ExprIf, scope: &Scope) -> Option<Branch> {
    if !is_checking(&found.cond) {
        return None;
    }
    Some(Branch {
        path: scope.path.clone(),
        line: line_of_node(found),
        kind: Kind::If,
        lits: expr_lits(&found.cond),
        body: block_lits(&found.then_branch),
        body_tokens: block_tokens(&found.then_branch),
        key: tokens(found),
        lookup: false,
        group: 0,
        computes: scope.computes,
    })
}

fn value_tokens(expr: &Expr) -> String {
    match expr {
        Expr::Block(block) => block_tokens(&block.block),
        other => tokens(other),
    }
}

fn block_tokens(block: &Block) -> String {
    match block.stmts.as_slice() {
        [Stmt::Expr(inner, None)] => tokens(inner),
        _ => tokens(block),
    }
}

fn collect_examples(changes: &[Change<'_>]) -> Vec<Example> {
    changes
        .iter()
        .filter(|change| is_rust(change.path))
        .filter_map(|change| change.after.or(change.before))
        .filter_map(parse)
        .flat_map(|file| test_examples(&file))
        .collect()
}

fn test_examples(file: &File) -> Vec<Example> {
    test_functions(file).iter().flat_map(|test| function_examples(&test.item)).collect()
}

fn function_examples(item: &ItemFn) -> Vec<Example> {
    let mut scan = Scan::default();
    scan.visit_block(&item.block);
    scan.asserts
        .iter()
        .filter_map(assertion_sides)
        .filter_map(|(left, right)| example(&left, &right, &scan.lets))
        .collect()
}

fn example(left: &Expr, right: &Expr, bindings: &[(String, Expr)]) -> Option<Example> {
    let (call, expected) = match calls_in(left, bindings).into_iter().next() {
        Some(call) => (call, right),
        None => (calls_in(right, bindings).into_iter().next()?, left),
    };
    let expected_tokens = tokens(expected);
    Some(Example {
        function: call.name,
        input: call.input,
        expected: expr_lits(expected),
        text: format!("{} == {}", call.text, expected_tokens),
        expected_tokens,
    })
}

fn assertion_sides(mac: &Macro) -> Option<(Expr, Expr)> {
    let mut args = parsed_args(mac).into_iter();
    let first = args.next()?;
    if mac.path.is_ident("assert_eq") {
        return args.next().map(|second| (first, second));
    }
    match first {
        Expr::Binary(binary) if matches!(binary.op, BinOp::Eq(_)) => {
            let ExprBinary { left, right, .. } = binary;
            Some((*left, *right))
        }
        _ => None,
    }
}

fn parsed_args(mac: &Macro) -> Vec<Expr> {
    Punctuated::<Expr, syn::Token![,]>::parse_terminated
        .parse2(mac.tokens.clone())
        .map_or_else(|_| Vec::new(), |args| args.into_iter().collect())
}

fn calls_in(expr: &Expr, bindings: &[(String, Expr)]) -> Vec<Call> {
    let mut finder = CallFinder { bindings: bindings.to_vec(), found: Vec::new() };
    finder.visit_expr(expr);
    finder.found
}

impl CallFinder {
    fn record(
        &mut self,
        name: Option<String>,
        args: &Punctuated<Expr, syn::Token![,]>,
        text: String,
    ) {
        let input: Vec<String> =
            args.iter().flat_map(|arg| expr_lits(resolve(arg, &self.bindings))).collect();
        let keep = !input.is_empty();
        self.found.extend(name.filter(|name| is_function_name(name) && keep).map(|name| Call {
            name,
            input,
            text,
        }));
    }
}

fn is_function_name(name: &str) -> bool {
    name.chars().next().is_some_and(char::is_lowercase)
}

fn call_name(func: &Expr) -> Option<String> {
    match func {
        Expr::Path(path) => path.path.segments.last().map(|segment| segment.ident.to_string()),
        _ => None,
    }
}

fn resolve<'a>(expr: &'a Expr, bindings: &'a [(String, Expr)]) -> &'a Expr {
    let inner = match expr {
        Expr::Reference(reference) => reference.expr.as_ref(),
        other => other,
    };
    match inner {
        Expr::Path(path) => bindings
            .iter()
            .find(|(name, _)| path.path.is_ident(name.as_str()))
            .map_or(inner, |(_, init)| init),
        _ => inner,
    }
}

fn literals_in(walk: impl FnOnce(&mut Literals)) -> Vec<String> {
    let mut found = Literals::default();
    walk(&mut found);
    found.0
}

fn expr_lits(expr: &Expr) -> Vec<String> {
    literals_in(|found| found.visit_expr(expr))
}

fn block_lits(block: &Block) -> Vec<String> {
    literals_in(|found| found.visit_block(block))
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

fn is_checking(cond: &Expr) -> bool {
    let mut checks = Checks::default();
    checks.visit_expr(cond);
    checks.0
}

fn is_assertion(path: &Path) -> bool {
    path.segments
        .last()
        .is_some_and(|segment| segment.ident == "assert_eq" || segment.ident == "assert")
}

fn binding_name(pat: &Pat) -> Option<String> {
    match pat {
        Pat::Type(typed) => pat_name(&typed.pat),
        other => pat_name(other),
    }
}

fn pat_name(pat: &Pat) -> Option<String> {
    match pat {
        Pat::Ident(ident) => Some(ident.ident.to_string()),
        _ => None,
    }
}

impl<'ast> Visit<'ast> for Literals {
    fn visit_expr_lit(&mut self, node: &'ast ExprLit) {
        self.0.push(literal_text(&node.lit));
    }

    fn visit_expr_unary(&mut self, node: &'ast ExprUnary) {
        match (&node.op, node.expr.as_ref()) {
            (UnOp::Neg(_), Expr::Lit(lit)) => self.0.push(format!("-{}", literal_text(&lit.lit))),
            _ => visit::visit_expr_unary(self, node),
        }
    }

    fn visit_macro(&mut self, node: &'ast Macro) {
        self.0.extend(parsed_args(node).iter().flat_map(expr_lits));
    }
}

impl<'ast> Visit<'ast> for Tuples {
    fn visit_expr_tuple(&mut self, node: &'ast ExprTuple) {
        self.0.push(node.clone());
        visit::visit_expr_tuple(self, node);
    }
}

impl<'ast> Visit<'ast> for Checks {
    fn visit_expr_binary(&mut self, node: &'ast ExprBinary) {
        self.0 |= matches!(node.op, BinOp::Eq(_));
        visit::visit_expr_binary(self, node);
    }

    fn visit_expr_method_call(&mut self, node: &'ast ExprMethodCall) {
        self.0 |= node.method == "contains";
        visit::visit_expr_method_call(self, node);
    }

    fn visit_macro(&mut self, node: &'ast Macro) {
        self.0 |= node.path.is_ident("matches");
    }
}

impl<'ast> Visit<'ast> for Keys {
    fn visit_arm(&mut self, node: &'ast Arm) {
        self.0.push(tokens(node));
        visit::visit_arm(self, node);
    }

    fn visit_expr_if(&mut self, node: &'ast ExprIf) {
        self.0.push(tokens(node));
        visit::visit_expr_if(self, node);
    }

    fn visit_expr_tuple(&mut self, node: &'ast ExprTuple) {
        self.0.push(tokens(node));
        visit::visit_expr_tuple(self, node);
    }
}

impl<'ast> Visit<'ast> for Scan {
    fn visit_local(&mut self, node: &'ast Local) {
        self.lets.extend(
            binding_name(&node.pat)
                .zip(node.init.as_ref())
                .map(|(name, init)| (name, init.expr.as_ref().clone())),
        );
        visit::visit_local(self, node);
    }

    fn visit_macro(&mut self, node: &'ast Macro) {
        self.asserts.extend(is_assertion(&node.path).then(|| node.clone()));
    }
}

impl<'ast> Visit<'ast> for CallFinder {
    fn visit_expr_call(&mut self, node: &'ast ExprCall) {
        visit::visit_expr_call(self, node);
        self.record(call_name(&node.func), &node.args, tokens(node));
    }

    fn visit_expr_method_call(&mut self, node: &'ast ExprMethodCall) {
        visit::visit_expr_method_call(self, node);
        self.record(Some(node.method.to_string()), &node.args, tokens(node));
    }
}

impl<'ast> Visit<'ast> for Shape {
    fn visit_expr(&mut self, node: &'ast Expr) {
        self.computes |= matches!(node, Expr::ForLoop(_) | Expr::While(_) | Expr::Loop(_));
        visit::visit_expr(self, node);
    }

    fn visit_expr_match(&mut self, node: &'ast ExprMatch) {
        self.matches.push(node.clone());
        visit::visit_expr_match(self, node);
    }

    fn visit_expr_if(&mut self, node: &'ast ExprIf) {
        self.ifs.push(node.clone());
        visit::visit_expr_if(self, node);
    }

    fn visit_expr_call(&mut self, node: &'ast ExprCall) {
        self.computes |= call_name(&node.func).is_some_and(|called| called == self.name);
        visit::visit_expr_call(self, node);
    }

    fn visit_expr_method_call(&mut self, node: &'ast ExprMethodCall) {
        self.computes |= node.method == self.name;
        visit::visit_expr_method_call(self, node);
    }

    fn visit_expr_path(&mut self, node: &'ast ExprPath) {
        node.path
            .segments
            .last()
            .into_iter()
            .for_each(|segment| self.paths.push(segment.ident.to_string()));
        visit::visit_expr_path(self, node);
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
}
