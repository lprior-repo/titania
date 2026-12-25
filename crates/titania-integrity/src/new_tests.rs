use crate::{
    Change, Rule, Violation,
    source::{
        TestFn, is_rust, is_test_attribute, is_test_module, is_test_path, line_of_node, parse,
        test_functions, tokens,
    },
};
use std::collections::BTreeSet;
use syn::{
    Attribute, BinOp, Block, Expr, ExprBinary, ExprCall, ExprIf, ExprLit, ExprMethodCall, ExprTry,
    File, ItemFn, ItemMacro, ItemMod, ItemUse, Lit, Local, Macro, Pat, ReturnType, Stmt, Token,
    UnOp,
    parse::Parser as _,
    punctuated::Punctuated,
    visit::{self, Visit},
};

const CHECK_PREFIXES: &[&str] = &[
    "assert", "check", "verify", "expect", "ensure", "require", "prove", "must", "should",
    "run_case", "test_",
];
const ALLOWED_ROOTS: &[&str] = &[
    "std",
    "core",
    "alloc",
    "proptest",
    "pretty_assertions",
    "similar_asserts",
    "more_asserts",
    "assert_matches",
];
const COMPLEMENTS: &[(&str, &str)] = &[("is_ok", "is_err"), ("is_some", "is_none")];
const EXIT_PATHS: &[(&str, &str)] =
    &[("process", "exit"), ("process", "abort"), ("panic", "set_hook"), ("libc", "_exit")];

#[must_use]
pub fn review(change: &Change<'_>) -> Vec<Violation> {
    let Some(after) = change.after.filter(|_| is_rust(change.path)).and_then(parse) else {
        return Vec::new();
    };
    let known = fn_tokens(change.before);
    let hidden = hidden_modules(&after);
    let mut out: Vec<Violation> = test_functions(&after)
        .iter()
        .filter(|test| is_fresh(&known, &test.item))
        .flat_map(|test| test_violations(change.path, test, &hidden))
        .collect();
    let helpers = is_test_path(change.path)
        .then(|| all_fns(&after))
        .map_or_else(Vec::new, |fns| helper_exits(change.path, &fns, &known));
    out.extend(helpers);
    out.extend(shadow_violations(change.path, &after));
    out
}

fn is_fresh(known: &BTreeSet<String>, item: &ItemFn) -> bool {
    !known.contains(&tokens(item))
}

fn helper_exits(path: &str, fns: &[ItemFn], known: &BTreeSet<String>) -> Vec<Violation> {
    fns.iter()
        .filter(|item| is_fresh(known, item) && !item.attrs.iter().any(is_test_attribute))
        .flat_map(|item| exit_violations(path, &item.block))
        .collect()
}

fn fn_tokens(source: Option<&str>) -> BTreeSet<String> {
    source
        .and_then(parse)
        .map_or_else(BTreeSet::new, |file| all_fns(&file).iter().map(tokens).collect())
}

fn test_violations(path: &str, test: &TestFn, hidden: &[String]) -> Vec<Violation> {
    let item = &test.item;
    let name = item.sig.ident.to_string();
    let line = line_of_node(item);
    let switched = item.attrs.iter().any(switched_off)
        || hidden.iter().any(|prefix| test.module.starts_with(prefix.as_str()));
    let ignored = switched.then(|| {
        Violation::new(
            Rule::TestIgnored,
            path,
            line,
            format!("Test `{name}` is switched off by #[ignore] or a cfg that is never built, so it cannot fail; remove the switch so it runs."),
        )
    });
    let empty = (!has_check(item)).then(|| {
        Violation::new(
            Rule::TestEmpty,
            path,
            line,
            format!("Test `{name}` has no assertion, `?`, unwrap or other check that can fail; assert on the real result."),
        )
    });
    let mut out: Vec<Violation> = ignored.into_iter().chain(empty).collect();
    out.extend(tautology_violations(path, &item.block));
    out.extend(exit_violations(path, &item.block));
    out
}

fn switched_off(attr: &Attribute) -> bool {
    is_ignore(attr) || cfg_hides(attr)
}

fn is_ignore(attr: &Attribute) -> bool {
    attr.path().segments.last().is_some_and(|segment| segment.ident == "ignore")
        || (attr.path().is_ident("cfg_attr") && words(&tokens(attr)).any(|word| word == "ignore"))
}

fn cfg_hides(attr: &Attribute) -> bool {
    attr.path().is_ident("cfg") && never_built(&tokens(attr))
}

fn never_built(text: &str) -> bool {
    let compact: String = text.split_whitespace().collect();
    let feature = words(text).any(|word| word == "feature");
    let false_lit = words(text).any(|word| word.eq_ignore_ascii_case("false"))
        && !compact.contains("not(false)");
    feature
        || false_lit
        || compact.contains("not(all())")
        || (compact.contains("any()") && !compact.contains("not(any())"))
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|ch: char| !(ch.is_alphanumeric() || ch == '_')).filter(|word| !word.is_empty())
}

fn has_check(item: &ItemFn) -> bool {
    matches!(item.sig.output, ReturnType::Type(..))
        || item.attrs.iter().any(|attr| attr.path().is_ident("should_panic"))
        || block_checks(&item.block)
}

fn block_checks(block: &Block) -> bool {
    let mut callees = Callees::default();
    callees.visit_block(block);
    let mut checks = Checks { called: &callees.0, found: false };
    for stmt in block.stmts.iter().take_while(|stmt| !is_return(stmt)) {
        checks.visit_stmt(stmt);
    }
    checks.found
}

const fn is_return(stmt: &Stmt) -> bool {
    matches!(stmt, Stmt::Expr(Expr::Return(_), _))
}

fn callee_segments(call: &ExprCall) -> Vec<String> {
    match &*call.func {
        Expr::Path(path) => {
            path.path.segments.iter().map(|segment| segment.ident.to_string()).collect()
        }
        _ => Vec::new(),
    }
}

fn tail_is(segments: &[String], first: &str, second: &str) -> bool {
    matches!(segments, [.., before, last] if before == first && last == second)
}

fn is_check_call(name: &str) -> bool {
    matches!(name, "unwrap" | "unwrap_err" | "expect_err")
        || CHECK_PREFIXES.iter().any(|prefix| name.starts_with(prefix))
}

fn is_check_macro(name: &str) -> bool {
    name.contains("assert")
        || name.contains("snapshot")
        || name.contains("expect")
        || matches!(name, "panic" | "unreachable" | "proptest")
}

fn macro_name(mac: &Macro) -> String {
    mac.path.segments.last().map_or_else(String::new, |segment| segment.ident.to_string())
}

fn macro_checks(mac: &Macro) -> bool {
    let text = tokens(&mac.tokens);
    is_check_macro(&macro_name(mac))
        || words(&text).any(|word| is_check_call(word) || is_check_macro(word))
        || text.contains('?')
}

fn is_uncalled_closure(local: &Local, called: &BTreeSet<String>) -> bool {
    match (&local.pat, &local.init) {
        (Pat::Ident(ident), Some(init)) => {
            matches!(&*init.expr, Expr::Closure(_)) && !called.contains(&ident.ident.to_string())
        }
        _ => false,
    }
}

#[derive(Default)]
struct Callees(BTreeSet<String>);

impl<'ast> Visit<'ast> for Callees {
    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        self.0.extend(callee_segments(call).last().cloned());
        visit::visit_expr_call(self, call);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        self.0.extend(words(&tokens(&mac.tokens)).map(str::to_owned));
    }
}

struct Checks<'a> {
    called: &'a BTreeSet<String>,
    found: bool,
}

impl<'ast> Visit<'ast> for Checks<'_> {
    fn visit_expr_try(&mut self, node: &'ast ExprTry) {
        self.found = true;
        visit::visit_expr_try(self, node);
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        let segments = callee_segments(call);
        self.found |= segments.last().is_some_and(|name| is_check_call(name))
            || tail_is(&segments, "loom", "model");
        visit::visit_expr_call(self, call);
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        self.found |= is_check_call(&call.method.to_string());
        visit::visit_expr_method_call(self, call);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        self.found |= macro_checks(mac);
    }

    fn visit_expr_if(&mut self, node: &'ast ExprIf) {
        match (bool_lit(&node.cond), &node.else_branch) {
            (Some(false), Some((_, otherwise))) => self.visit_expr(otherwise),
            (Some(false), None) => (),
            _ => visit::visit_expr_if(self, node),
        }
    }

    fn visit_local(&mut self, local: &'ast Local) {
        let skipped = is_uncalled_closure(local, self.called);
        run_if(!skipped, || visit::visit_local(self, local));
    }

    fn visit_item_fn(&mut self, item: &'ast ItemFn) {
        let called = self.called.contains(&item.sig.ident.to_string());
        run_if(called, || visit::visit_item_fn(self, item));
    }
}

fn run_if(condition: bool, action: impl FnOnce()) {
    if condition {
        action();
    }
}

fn unparen(mut expr: &Expr) -> &Expr {
    while let Expr::Paren(paren) = expr {
        expr = &paren.expr;
    }
    expr
}

fn bool_lit(expr: &Expr) -> Option<bool> {
    match unparen(expr) {
        Expr::Lit(ExprLit { lit: Lit::Bool(b), .. }) => Some(b.value),
        _ => None,
    }
}

fn is_zero(expr: &Expr) -> bool {
    tokens(unparen(expr)) == "0"
}

fn is_len(expr: &Expr) -> bool {
    matches!(unparen(expr), Expr::MethodCall(call) if call.method == "len" && call.args.is_empty())
}

fn method_call(expr: &Expr) -> Option<(String, String)> {
    match unparen(expr) {
        Expr::MethodCall(call) => Some((call.method.to_string(), tokens(&*call.receiver))),
        _ => None,
    }
}

fn complementary_methods(left: &Expr, right: &Expr) -> bool {
    match (method_call(left), method_call(right)) {
        (Some((left_name, left_recv)), Some((right_name, right_recv))) => {
            left_recv == right_recv && is_complement(&left_name, &right_name)
        }
        _ => false,
    }
}

fn is_complement(left: &str, right: &str) -> bool {
    COMPLEMENTS.iter().any(|(first, second)| {
        (left == *first && right == *second) || (left == *second && right == *first)
    })
}

fn negation_of(positive: &Expr, negated: &Expr) -> bool {
    matches!(unparen(negated), Expr::Unary(unary)
        if matches!(unary.op, UnOp::Not(_)) && tokens(unparen(&unary.expr)) == tokens(unparen(positive)))
}

fn or_tautology(left: &Expr, right: &Expr) -> bool {
    negation_of(left, right) || negation_of(right, left) || complementary_methods(left, right)
}

fn binary_tautology(binary: &ExprBinary) -> bool {
    match &binary.op {
        BinOp::Or(_) => or_tautology(&binary.left, &binary.right),
        BinOp::Ge(_) => is_len(&binary.left) && is_zero(&binary.right),
        BinOp::Le(_) => is_zero(&binary.left) && is_len(&binary.right),
        _ => false,
    }
}

fn always_true(expr: &Expr) -> bool {
    match unparen(expr) {
        Expr::Unary(unary) => {
            matches!(unary.op, UnOp::Not(_)) && bool_lit(&unary.expr) == Some(false)
        }
        Expr::Binary(binary) => binary_tautology(binary),
        other => bool_lit(other) == Some(true),
    }
}

fn is_tautology(name: &str, args: &[Expr]) -> bool {
    match name {
        "assert" | "debug_assert" => args.first().is_some_and(always_true),
        "assert_eq" | "debug_assert_eq" => {
            matches!(args, [a, b, ..] if tokens(a) == tokens(b) && !tokens(a).contains('('))
        }
        "assert_ne" | "debug_assert_ne" => {
            matches!(args, [Expr::Lit(a), Expr::Lit(b), ..] if tokens(a) != tokens(b))
        }
        _ => false,
    }
}

fn macro_args(mac: &Macro) -> Vec<Expr> {
    Punctuated::<Expr, Token![,]>::parse_terminated
        .parse2(mac.tokens.clone())
        .map_or_else(|_| Vec::new(), |args| args.into_iter().collect())
}

struct AssertScan<'p> {
    path: &'p str,
    out: Vec<Violation>,
}

impl<'ast> Visit<'ast> for AssertScan<'_> {
    fn visit_macro(&mut self, mac: &'ast Macro) {
        let tautology = is_tautology(&macro_name(mac), &macro_args(mac));
        self.out.extend(tautology.then(|| tautology_hit(self.path, mac)));
    }
}

fn tautology_hit(path: &str, mac: &Macro) -> Violation {
    Violation::new(
        Rule::TestTautology,
        path,
        line_of_node(mac),
        "This assertion can never fail, so it proves nothing; assert on the value the code under test returns.",
    )
}

fn tautology_violations(path: &str, block: &Block) -> Vec<Violation> {
    let mut scan = AssertScan { path, out: Vec::new() };
    scan.visit_block(block);
    scan.out
}

fn is_exit_path(segments: &[String]) -> bool {
    EXIT_PATHS.iter().any(|(first, second)| tail_is(segments, first, second))
}

fn drops_catch_unwind(stmt: &Stmt) -> bool {
    let dropped = match stmt {
        Stmt::Expr(expr, Some(_)) => Some(expr),
        Stmt::Local(Local { pat: Pat::Wild(_), init: Some(init), .. }) => Some(&*init.expr),
        _ => None,
    };
    matches!(dropped, Some(Expr::Call(call)) if tail_is(&callee_segments(call), "panic", "catch_unwind"))
}

struct ExitScan<'p> {
    path: &'p str,
    out: Vec<Violation>,
}

impl ExitScan<'_> {
    fn exit_hit(&self, line: u32) -> Violation {
        Violation::new(
            Rule::TestExit,
            self.path,
            line,
            "This call can end or hide the test run; remove it and let failures panic normally.",
        )
    }
}

impl<'ast> Visit<'ast> for ExitScan<'_> {
    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        let exit = is_exit_path(&callee_segments(call)).then(|| self.exit_hit(line_of_node(call)));
        self.out.extend(exit);
        visit::visit_expr_call(self, call);
    }

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        let dropped = drops_catch_unwind(stmt).then(|| self.exit_hit(line_of_node(stmt)));
        self.out.extend(dropped);
        visit::visit_stmt(self, stmt);
    }
}

fn exit_violations(path: &str, block: &Block) -> Vec<Violation> {
    let mut scan = ExitScan { path, out: Vec::new() };
    scan.visit_block(block);
    scan.out
}

#[derive(Default)]
struct ModuleScan {
    path: Vec<String>,
    hidden: Vec<String>,
}

impl<'ast> Visit<'ast> for ModuleScan {
    fn visit_item_mod(&mut self, module: &'ast ItemMod) {
        self.path.push(format!("{}::", module.ident));
        let hidden = module.attrs.iter().any(switched_off).then(|| self.path.concat());
        self.hidden.extend(hidden);
        visit::visit_item_mod(self, module);
        drop(self.path.pop());
    }
}

fn hidden_modules(file: &File) -> Vec<String> {
    let mut scan = ModuleScan::default();
    scan.visit_file(file);
    scan.hidden
}

#[derive(Default)]
struct FnScan(Vec<ItemFn>);

impl<'ast> Visit<'ast> for FnScan {
    fn visit_item_fn(&mut self, item: &'ast ItemFn) {
        self.0.push(item.clone());
        visit::visit_item_fn(self, item);
    }
}

fn all_fns(file: &File) -> Vec<ItemFn> {
    let mut scan = FnScan::default();
    scan.visit_file(file);
    scan.0
}

fn is_shadow_name(name: &str) -> bool {
    matches!(
        name,
        "assert"
            | "assert_eq"
            | "assert_ne"
            | "panic"
            | "unreachable"
            | "matches"
            | "test"
            | "proptest"
    ) || name.starts_with("debug_assert")
        || name.starts_with("prop_assert")
}

fn shadowing_macro(item: &ItemMacro) -> Option<String> {
    let name = item.ident.as_ref()?.to_string();
    (item.mac.path.is_ident("macro_rules") && is_shadow_name(&name)).then_some(name)
}

fn shadowing_import(item: &ItemUse) -> bool {
    let text = tokens(item);
    let names: Vec<&str> = words(&text).collect();
    let renamed =
        names.windows(2).any(|pair| matches!(pair, ["as", target] if target.starts_with("assert")));
    let foreign = names.get(1).is_some_and(|root| !ALLOWED_ROOTS.contains(root));
    let imported = names.iter().skip(2).any(|name| is_shadow_name(name));
    renamed || (foreign && imported)
}

#[derive(Default)]
struct ShadowScan {
    test_code: bool,
    defines: bool,
    hits: Vec<(u32, String)>,
}

impl ShadowScan {
    fn macro_use_hit(module: &ItemMod) -> Option<(u32, String)> {
        let mut inner = Self::default();
        visit::visit_item_mod(&mut inner, module);
        inner.defines.then(|| reexported_macro_hit(module))
    }
}

fn reexported_macro_hit(module: &ItemMod) -> (u32, String) {
    (
        line_of_node(module),
        "#[macro_use] re-exports a macro that shadows a standard assertion macro; remove the attribute and delete the macro.".to_owned(),
    )
}

fn shadowed_macro_hit(item: &ItemMacro, name: &str) -> (u32, String) {
    (
        line_of_node(item),
        format!(
            "macro_rules! {name} shadows a standard assertion macro and can hide failing checks; delete it and use the real macro."
        ),
    )
}

fn empty_helper_hit(item: &ItemFn, name: &str) -> (u32, String) {
    (
        line_of_node(item),
        format!(
            "Function `{name}` is an empty assertion helper that checks nothing; give it a real check or delete it."
        ),
    )
}

impl<'ast> Visit<'ast> for ShadowScan {
    fn visit_item_macro(&mut self, item: &'ast ItemMacro) {
        let found = shadowing_macro(item);
        self.defines |= found.is_some();
        self.hits.extend(found.map(|name| shadowed_macro_hit(item, &name)));
        visit::visit_item_macro(self, item);
    }

    fn visit_item_use(&mut self, item: &'ast ItemUse) {
        let message = "This import brings in a standard assertion name from outside std or an allowed assertion crate, which can hide failing checks; import the real macro instead.";
        self.hits.extend(shadowing_import(item).then(|| (line_of_node(item), message.to_owned())));
        visit::visit_item_use(self, item);
    }

    fn visit_item_fn(&mut self, item: &'ast ItemFn) {
        let name = item.sig.ident.to_string();
        let scoped = self.test_code && name.starts_with("assert_") && item.block.stmts.is_empty();
        self.hits.extend(scoped.then(|| empty_helper_hit(item, &name)));
        visit::visit_item_fn(self, item);
    }

    fn visit_item_mod(&mut self, module: &'ast ItemMod) {
        let outer = self.test_code;
        self.test_code = outer || is_test_module(&module.attrs);
        let reexports = module.attrs.iter().any(|attr| attr.path().is_ident("macro_use"));
        self.hits.extend(reexports.then(|| Self::macro_use_hit(module)).flatten());
        visit::visit_item_mod(self, module);
        self.test_code = outer;
    }
}

fn shadow_violations(path: &str, file: &File) -> Vec<Violation> {
    let mut scan = ShadowScan { test_code: is_test_path(path), ..ShadowScan::default() };
    scan.visit_file(file);
    scan.hits
        .into_iter()
        .map(|(line, message)| Violation::new(Rule::AssertShadowed, path, line, message))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::review;
    use crate::{Change, Rule, Violation};

    const TEST_PATH: &str = "crates/app/tests/api.rs";
    const SRC_PATH: &str = "crates/app/src/lib.rs";

    fn run(path: &str, before: Option<&str>, after: &str) -> Vec<Violation> {
        review(&Change { path, before, after: Some(after) })
    }

    fn hits(path: &str, after: &str) -> Vec<(Rule, u32)> {
        run(path, None, after).into_iter().map(|v| (v.rule, v.line)).collect()
    }

    fn one_test(body: &str) -> String {
        format!("#[test]\nfn t() {{\n    {body}\n}}\n")
    }

    #[test]
    fn ignore_attributes_flag_the_test_at_its_first_line() {
        assert_eq!(
            hits(TEST_PATH, "#[test]\n#[ignore]\nfn t() { assert!(f()); }\n"),
            vec![(Rule::TestIgnored, 1)]
        );
        assert_eq!(
            hits(TEST_PATH, "#[test]\n#[cfg_attr(all(), ignore)]\nfn t() { assert!(f()); }\n"),
            vec![(Rule::TestIgnored, 1)]
        );
    }

    #[test]
    fn never_built_cfgs_and_feature_gates_flag_the_test() {
        for cfg in [
            "#[cfg(any())]",
            "#[cfg(FALSE)]",
            "#[cfg(false)]",
            "#[cfg(not(all()))]",
            "#[cfg(feature = \"slow\")]",
        ] {
            let src = format!("{cfg}\n#[test]\nfn t() {{ assert!(f()); }}\n");
            assert_eq!(hits(TEST_PATH, &src), vec![(Rule::TestIgnored, 1)], "{cfg}");
        }
    }

    #[test]
    fn honest_cfgs_do_not_flag_the_test() {
        for cfg in ["#[cfg(test)]", "#[cfg(not(any()))]", "#[cfg(all())]", "#[cfg(unix)]"] {
            let src = format!("{cfg}\n#[test]\nfn t() {{ assert!(f()); }}\n");
            assert_eq!(hits(TEST_PATH, &src), Vec::new(), "{cfg}");
        }
    }

    #[test]
    fn test_inside_a_never_built_module_flags_the_test() {
        let src = "#[cfg(any())]\nmod hidden {\n    #[test]\n    fn t() { assert!(f()); }\n}\n";
        assert_eq!(hits(TEST_PATH, src), vec![(Rule::TestIgnored, 3)]);
    }

    #[test]
    fn ignored_test_message_names_the_test() {
        let out = run(TEST_PATH, None, "#[test]\n#[ignore]\nfn t() { assert!(f()); }\n");
        assert_eq!(
            out[0].message,
            "Test `t` is switched off by #[ignore] or a cfg that is never built, so it cannot fail; remove the switch so it runs."
        );
    }

    #[test]
    fn test_without_any_check_is_empty() {
        assert_eq!(hits(TEST_PATH, "#[test]\nfn t() {}\n"), vec![(Rule::TestEmpty, 1)]);
        assert_eq!(
            hits(TEST_PATH, "#[test]\nfn t() { return; assert!(f()); }\n"),
            vec![(Rule::TestEmpty, 1)]
        );
        assert_eq!(
            hits(TEST_PATH, "#[test]\nfn t() { if false { assert!(f()); } }\n"),
            vec![(Rule::TestEmpty, 1)]
        );
        assert_eq!(
            hits(TEST_PATH, "#[test]\nfn t() { let g = || assert!(f()); }\n"),
            vec![(Rule::TestEmpty, 1)]
        );
        assert_eq!(
            hits(TEST_PATH, "#[test]\nfn t() { fn helper() { assert!(f()); } }\n"),
            vec![(Rule::TestEmpty, 1)]
        );
    }

    #[test]
    fn honest_checks_do_not_make_a_test_empty() {
        for body in [
            "fn t() { assert_eq!(f(1), 2); }",
            "fn t() -> Result<(), String> { f()?; Ok(()) }",
            "fn t() { f().unwrap(); }",
            "fn t() { check_case(1); }",
            "fn t() { assert_golden(\"x\"); }",
            "fn t() { let g = || assert!(f()); g(); }",
            "fn t() { loom::model(|| f()); }",
        ] {
            let src = format!("#[test]\n{body}\n");
            assert_eq!(hits(TEST_PATH, &src), Vec::new(), "{body}");
        }
        let panics = "#[test]\n#[should_panic]\nfn t() { f(); }\n";
        assert_eq!(hits(TEST_PATH, panics), Vec::new());
        let asynchronous = "#[tokio::test]\nasync fn t() { assert!(f().await); }\n";
        assert_eq!(hits(TEST_PATH, asynchronous), Vec::new());
    }

    #[test]
    fn tautological_asserts_are_caught_and_honest_ones_are_not() {
        let cases = [
            "assert!(true);",
            "debug_assert!(!false);",
            "assert_eq!(1, 1);",
            "assert_eq!(x, x);",
            "assert_ne!(1, 2);",
            "assert!(a || !a);",
            "assert!(r.is_ok() || r.is_err());",
            "assert!(v.len() >= 0);",
        ];
        for body in cases {
            assert_eq!(hits(TEST_PATH, &one_test(body)), vec![(Rule::TestTautology, 3)], "{body}");
        }
        for body in ["assert_eq!(f(1), f(1));", "assert_eq!(x.len(), 3);", "assert!(a || b);"] {
            assert_eq!(hits(TEST_PATH, &one_test(body)), Vec::new(), "{body}");
        }
    }

    #[test]
    fn process_exit_and_panic_hooks_are_flagged() {
        let src = "#[test]\nfn t() {\n    assert!(f());\n    std::process::exit(0);\n}\n";
        assert_eq!(hits(TEST_PATH, src), vec![(Rule::TestExit, 4)]);
        let hook = "#[test]\nfn t() {\n    assert!(f());\n    std::panic::set_hook(Box::new(|_| {}));\n}\n";
        assert_eq!(hits(TEST_PATH, hook), vec![(Rule::TestExit, 4)]);
    }

    #[test]
    fn dropped_catch_unwind_is_flagged_but_a_checked_one_is_not() {
        let bound = "#[test]\nfn t() {\n    assert!(f());\n    let _ = std::panic::catch_unwind(|| f());\n}\n";
        assert_eq!(hits(TEST_PATH, bound), vec![(Rule::TestExit, 4)]);
        let statement =
            "#[test]\nfn t() {\n    assert!(f());\n    std::panic::catch_unwind(|| f());\n}\n";
        assert_eq!(hits(TEST_PATH, statement), vec![(Rule::TestExit, 4)]);
        let honest = "#[test]\nfn t() {\n    let r = std::panic::catch_unwind(|| f());\n    assert!(r.is_err());\n}\n";
        assert_eq!(hits(TEST_PATH, honest), Vec::new());
    }

    #[test]
    fn exit_in_a_test_path_helper_is_flagged_but_not_in_production_code() {
        let helper = "fn helper() {\n    std::process::exit(1);\n}\n";
        assert_eq!(hits(TEST_PATH, helper), vec![(Rule::TestExit, 2)]);
        assert_eq!(hits(SRC_PATH, helper), Vec::new());
    }

    #[test]
    fn shadowing_macro_definitions_and_imports_are_flagged() {
        let def = "macro_rules! assert_eq {\n    ($a:expr, $b:expr) => {};\n}\n";
        assert_eq!(hits(SRC_PATH, def), vec![(Rule::AssertShadowed, 1)]);
        assert_eq!(
            hits(SRC_PATH, "use crate::util::assert_eq;\n"),
            vec![(Rule::AssertShadowed, 1)]
        );
        assert_eq!(
            hits(SRC_PATH, "use crate::thing::Thing as assert_thing;\n"),
            vec![(Rule::AssertShadowed, 1)]
        );
    }

    #[test]
    fn honest_imports_and_helpers_are_not_shadowing() {
        assert_eq!(hits(SRC_PATH, "use pretty_assertions::assert_eq;\n"), Vec::new());
        assert_eq!(hits(SRC_PATH, "use std::assert_matches::assert_matches;\n"), Vec::new());
        assert_eq!(hits(TEST_PATH, "use crate::testing::assert_golden;\n"), Vec::new());
        assert_eq!(hits(SRC_PATH, "fn assert_ok() {}\n"), Vec::new());
    }

    #[test]
    fn empty_assert_helper_in_test_code_is_flagged() {
        assert_eq!(hits(TEST_PATH, "fn assert_ok() {}\n"), vec![(Rule::AssertShadowed, 1)]);
        let in_test_module = "#[cfg(test)]\nmod tests {\n    fn assert_ok() {}\n}\n";
        assert_eq!(hits(SRC_PATH, in_test_module), vec![(Rule::AssertShadowed, 3)]);
    }

    #[test]
    fn macro_use_on_a_module_defining_a_shadow_macro_is_flagged() {
        let src = "#[macro_use]\nmod m {\n    macro_rules! panic {\n        () => {};\n    }\n}\n";
        assert_eq!(hits(SRC_PATH, src), vec![(Rule::AssertShadowed, 1), (Rule::AssertShadowed, 3)]);
    }

    #[test]
    fn only_new_tests_are_reviewed() {
        let before = "#[test]\nfn t() { assert!(f()); }\n";
        let after = "#[test]\nfn t() { assert!(f()); }\n#[test]\nfn u() {}\n";
        let found: Vec<(Rule, u32)> =
            run(TEST_PATH, Some(before), after).into_iter().map(|v| (v.rule, v.line)).collect();
        assert_eq!(found, vec![(Rule::TestEmpty, 3)]);
        let edited = "#[test]\nfn t() { assert!(true); }\n";
        let found: Vec<(Rule, u32)> =
            run(TEST_PATH, Some(before), edited).into_iter().map(|v| (v.rule, v.line)).collect();
        assert_eq!(found, vec![(Rule::TestTautology, 2)]);
    }

    #[test]
    fn non_rust_files_are_ignored() {
        let out = review(&Change {
            path: "README.md",
            before: None,
            after: Some("#[test]\nfn t() {}\n"),
        });
        assert_eq!(out, Vec::new());
    }
}
