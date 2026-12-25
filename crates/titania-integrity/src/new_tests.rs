use crate::{
    Change, Rule, Violation,
    proofs::{Table, Tok, flatten, is_constant, is_name, line_at, starts, tail, text_at, until},
    source::{
        is_rust, is_test_attribute, is_test_module, is_test_path, line_of_node, parse, tokens,
    },
};
use proc_macro2::{Delimiter, TokenStream, TokenTree};
use quote::{ToTokens as _, quote};
use std::collections::BTreeSet;
use syn::{
    Attribute, BinOp, Block, Expr, ExprBinary, ExprCall, ExprForLoop, ExprIf, ExprLit, ExprMatch,
    ExprMethodCall, ExprTry, ExprWhile, File, Ident, ImplItem, ImplItemFn, Item, ItemExternCrate,
    ItemFn, ItemImpl, ItemMacro, ItemMod, ItemUse, Lit, Local, Macro, Meta, Pat, ReturnType, Stmt,
    Token, UnOp, UseGlob, UseName, UsePath, UseRename,
    ext::IdentExt as _,
    parse::Parser as _,
    punctuated::Punctuated,
    visit::{self, Visit},
};

const CHECK_PREFIXES: &[&str] = &[
    "assert", "check", "verify", "expect", "ensure", "require", "prove", "must", "should",
    "run_case", "test_",
];
const VALUE_PREFIXES: &[&str] = &["checked", "expected", "required", "verified"];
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
const LOCAL_ROOTS: &[&str] = &["crate", "self", "super", "tokio"];
const COMPLEMENTS: &[(&str, &str)] = &[("is_ok", "is_err"), ("is_some", "is_none")];
const EXITS: Table = &[
    ("process", &["exit", "abort"]),
    ("libc", &["_exit", "_Exit", "exit", "abort", "quick_exit", "execv", "execve", "execvp"]),
    ("unistd", &["_exit", "execv", "execve", "execvp"]),
];
const FUZZ_EXITS: Table = &[("process", &["exit"]), ("libc", &["_exit", "_Exit", "exit"])];
const HOOKS: Table = &[("panic", &["set_hook"])];
const STDOUT_PATHS: &[&str] = &["/dev/stdout", "/dev/fd/1", "/proc/self/fd/1"];
const TYPE_CHECKS: &[&str] = &["Send", "Sync", "Unpin", "static"];
const EXIT_MESSAGE: &str =
    "This call can end or hide the test run; remove it and let failures panic normally.";
const SHIPPED_EXIT_MESSAGE: &str = "This ends the whole process, so a test that reaches it stops without failing; return an error and exit only from main.rs or src/bin.";
const OUTPUT_MESSAGE: &str = "This test can write its own lines into the real test output and fake a result; remove it and print with println! instead.";

pub(crate) struct Import {
    pub(crate) name: String,
    pub(crate) path: Vec<String>,
}

#[derive(Default)]
struct Imports {
    prefix: Vec<String>,
    found: Vec<Import>,
}

impl Imports {
    fn leaf(&mut self, source: &str, name: &str) {
        let mut path = self.prefix.clone();
        path.extend((source != "self").then(|| source.to_owned()));
        let name = path.last().filter(|_| name == "self").map_or(name, String::as_str).to_owned();
        self.found.push(Import { name, path });
    }
}

impl<'ast> Visit<'ast> for Imports {
    fn visit_use_path(&mut self, node: &'ast UsePath) {
        self.prefix.push(plain(&node.ident));
        visit::visit_use_path(self, node);
        drop(self.prefix.pop());
    }

    fn visit_use_name(&mut self, node: &'ast UseName) {
        self.leaf(&plain(&node.ident), &plain(&node.ident));
    }

    fn visit_use_rename(&mut self, node: &'ast UseRename) {
        self.leaf(&plain(&node.ident), &plain(&node.rename));
    }

    fn visit_use_glob(&mut self, _: &'ast UseGlob) {
        self.leaf("*", "*");
    }

    fn visit_item_extern_crate(&mut self, node: &'ast ItemExternCrate) {
        let name = node.rename.as_ref().map_or(&node.ident, |(_, rename)| rename);
        self.leaf(&plain(&node.ident), &plain(name));
    }
}

fn plain(ident: &Ident) -> String {
    ident.unraw().to_string()
}

pub(crate) fn imports(item: &Item) -> Vec<Import> {
    let mut scan = Imports::default();
    scan.visit_item(item);
    scan.found
}

fn file_imports(file: &File) -> Vec<Import> {
    let mut scan = Imports::default();
    scan.visit_file(file);
    scan.found
}

struct Unit {
    hidden: bool,
    test: bool,
    random: bool,
    item: Item,
}

#[derive(Default)]
struct Units {
    hidden: bool,
    test: bool,
    found: Vec<Unit>,
}

impl Units {
    const fn unit(&self, test: bool, item: Item) -> Unit {
        Unit { hidden: self.hidden, test: self.test || test, random: false, item }
    }

    fn push_macro(&mut self, item: &ItemMacro) {
        let random = matches!(macro_name(&item.mac).as_str(), "proptest" | "quickcheck");
        let generated = generated_tests(item.mac.tokens.clone());
        let itself = self.unit(!generated.is_empty(), Item::Macro(item.clone()));
        let tests = generated.into_iter().map(|test| self.unit(true, Item::Fn(test)));
        let tests: Vec<Unit> = tests.map(|unit| Unit { random, ..unit }).collect();
        self.found.push(itself);
        self.found.extend(tests);
    }

    fn push_item(&mut self, item: &Item) {
        let test = matches!(item, Item::Fn(function) if is_test(function));
        self.found.push(self.unit(test, item.clone()));
        run_if(!test, || visit::visit_item(self, item));
    }
}

impl<'ast> Visit<'ast> for Units {
    fn visit_item(&mut self, item: &'ast Item) {
        match item {
            Item::Mod(module) => self.visit_item_mod(module),
            Item::Macro(node) => self.push_macro(node),
            _ => self.push_item(item),
        }
    }

    fn visit_item_mod(&mut self, module: &'ast ItemMod) {
        let outer = (self.hidden, self.test);
        self.hidden |= module.attrs.iter().any(switched_off);
        self.test |= is_test_module(&module.attrs);
        visit::visit_item_mod(self, module);
        (self.hidden, self.test) = outer;
    }
}

fn units(path: &str, file: &File) -> Vec<Unit> {
    let hidden = file.attrs.iter().any(switched_off);
    let mut scan = Units { hidden, test: is_test_path(path), found: Vec::new() };
    scan.visit_file(file);
    scan.found
}

fn is_test(item: &ItemFn) -> bool {
    item.attrs.iter().any(is_test_attribute)
}

fn generated_tests(root: TokenStream) -> Vec<ItemFn> {
    let mut found = Vec::new();
    let mut stack = vec![root];
    while let Some(stream) = stack.pop() {
        let trees: Vec<TokenTree> = stream.into_iter().collect();
        found.extend((0..trees.len()).filter_map(|at| generated_test(&trees, at)));
        stack.extend(trees.into_iter().filter_map(|tree| match tree {
            TokenTree::Group(group) => Some(group.stream()),
            _ => None,
        }));
    }
    found
}

fn generated_test(trees: &[TokenTree], at: usize) -> Option<ItemFn> {
    let (before, rest) = trees.split_at_checked(at)?;
    let keyword = rest.first()?;
    let attrs = attributes_before(before).filter(|_| keyword.to_string() == "fn")?;
    let name = match rest.get(1) {
        Some(TokenTree::Ident(name)) => name.clone(),
        _ => Ident::new("generated", keyword.span()),
    };
    let body = rest.iter().find(|tree| is_group(tree, Delimiter::Brace))?;
    let Ok(test) = syn::parse2::<ItemFn>(quote!(#(#attrs)* fn #name() #body))
        .or_else(|_| syn::parse2(quote!(#(#attrs)* fn #name() { check_generated() })))
    else {
        return None;
    };
    Some(test).filter(is_test)
}

fn attributes_before(trees: &[TokenTree]) -> Option<&[TokenTree]> {
    let words = trees.iter().rev().take_while(|tree| matches!(tree, TokenTree::Ident(_))).count();
    let trees = trees.get(..trees.len().saturating_sub(words))?;
    let pairs = trees.rchunks(2).take_while(|pair| is_attribute(pair)).count();
    trees.get(trees.len().saturating_sub(pairs.saturating_mul(2))..)
}

fn is_group(tree: &TokenTree, delimiter: Delimiter) -> bool {
    matches!(tree, TokenTree::Group(group) if group.delimiter() == delimiter)
}

fn is_attribute(pair: &[TokenTree]) -> bool {
    matches!(pair, [TokenTree::Punct(hash), body] if hash.as_char() == '#' && is_group(body, Delimiter::Bracket))
}

struct Facts<'a> {
    path: &'a str,
    imports: Vec<Import>,
    helpers: BTreeSet<String>,
    exits: Table,
    opens_files: bool,
    prints_raw: bool,
    replaces_process: bool,
    marker_types: BTreeSet<String>,
}

impl<'a> Facts<'a> {
    fn new(path: &'a str, file: &File, units: &[Unit]) -> Self {
        let imports = file_imports(file);
        let toks = flatten(file.to_token_stream());
        let mentions = |names: &[&str]| toks.iter().any(|tok| names.contains(&tok.text.as_str()));
        let direct = starts(&toks, &["stdout", "(", ")"])
            .into_iter()
            .any(|at| at == 0 || text_at(&toks, at.saturating_sub(1)) != ".");
        let fuzz = path.starts_with("fuzz/")
            && file.attrs.iter().any(|attr| attr.path().is_ident("no_main"));
        Self {
            path,
            helpers: checking_helpers(units),
            exits: exits_for(fuzz),
            opens_files: mentions(&["File", "OpenOptions", "fs"]),
            prints_raw: direct || renamed(&imports, "stdout").next().is_some(),
            replaces_process: mentions(&["CommandExt"]) || imports.iter().any(is_unix_prelude),
            marker_types: units.iter().filter_map(|unit| marker_type(&unit.item)).collect(),
            imports,
        }
    }

    fn ships(&self) -> bool {
        let parts: Vec<&str> = self.path.split('/').collect();
        !matches!(parts.last(), Some(&("main.rs" | "build.rs")))
            && !parts.windows(2).any(|pair| pair == ["src", "bin"])
            && !parts.contains(&"examples")
    }

    fn exit_lines(&self, toks: &[Tok], exits: Table) -> Vec<u32> {
        let direct = exits
            .iter()
            .flat_map(|(module, functions)| module_exits(&self.imports, toks, module, functions));
        direct.chain(foreign_exits(toks, exits)).collect()
    }

    fn fakes_output(&self, text: &str) -> bool {
        let literal = text.split_once('"').and_then(|(_, rest)| rest.rsplit_once('"'));
        (self.opens_files && literal.is_some_and(|(path, _)| STDOUT_PATHS.contains(&path)))
            || (self.prints_raw && is_fake_result(text))
    }

    fn output_lines(&self, toks: &[Tok]) -> Vec<u32> {
        toks.iter()
            .filter(|tok| tok.text.contains('"'))
            .filter(|tok| self.fakes_output(&tok.text))
            .map(|tok| tok.line)
            .collect()
    }

    fn replacement_lines(&self, toks: &[Tok]) -> Vec<u32> {
        starts(toks, &[".", "exec", "(", ")"])
            .into_iter()
            .chain(starts(toks, &["CommandExt", ":", ":", "exec"]))
            .filter(|_| self.replaces_process)
            .map(|at| line_at(toks, at))
            .collect()
    }
}

const fn exits_for(fuzz: bool) -> Table {
    if fuzz { FUZZ_EXITS } else { EXITS }
}

fn checking_helpers(units: &[Unit]) -> BTreeSet<String> {
    let blocks: Vec<(&Ident, &Block)> = units
        .iter()
        .filter(|unit| unit.test)
        .flat_map(|unit| match &unit.item {
            Item::Fn(function) => vec![(&function.sig.ident, &*function.block)],
            Item::Impl(node) => node.items.iter().filter_map(method_block).collect(),
            _ => Vec::new(),
        })
        .collect();
    (0..3).fold(BTreeSet::new(), |known, _| {
        let checks = |(_, block): &&(&Ident, &Block)| block_checks(block, &known);
        blocks.iter().filter(checks).map(|(name, _)| plain(name)).collect()
    })
}

const fn method_block(item: &ImplItem) -> Option<(&Ident, &Block)> {
    match item {
        ImplItem::Fn(function) => Some((&function.sig.ident, &function.block)),
        _ => None,
    }
}

fn module_exits(imports: &[Import], toks: &[Tok], module: &str, functions: &[&str]) -> Vec<u32> {
    renamed(imports, module)
        .chain([module])
        .flat_map(|name| starts(toks, &[name, ":", ":"]).into_iter().map(move |at| (at, name)))
        .filter(|(at, name)| !is_own_module(imports, toks, *at, name))
        .filter(|(at, _)| mentions_exit(module, functions, tail(toks, at.saturating_add(3))))
        .map(|(at, _)| line_at(toks, at))
        .collect()
}

fn is_own_module(imports: &[Import], toks: &[Tok], at: usize, name: &str) -> bool {
    let is_own = |root: &str| matches!(root, "crate" | "self" | "super");
    let root = at.checked_sub(3).filter(|&root| text_at(toks, root.saturating_add(1)) == ":");
    let named = |import: &Import| {
        import.name == name && import.path.first().is_some_and(|root| is_own(root))
    };
    !imports.iter().any(is_process_module)
        && root.map_or_else(|| imports.iter().any(named), |root| is_own(text_at(toks, root)))
}

fn is_process_module(import: &Import) -> bool {
    matches!(import.path.as_slice(), [root, module] if root == "std" && module == "process")
}

fn is_unix_prelude(import: &Import) -> bool {
    import.name == "*" && import.path.iter().any(|part| part == "unix")
}

fn shared_exit(item: &Item) -> Option<u32> {
    match item {
        Item::Use(node) if !matches!(node.vis, syn::Visibility::Inherited) => {
            imports(item).iter().any(is_process_module).then(|| line_of_node(node))
        }
        _ => None,
    }
}

fn renamed<'a>(imports: &'a [Import], target: &'a str) -> impl Iterator<Item = &'a str> {
    imports
        .iter()
        .filter(move |import| {
            import.name != target && import.path.last().is_some_and(|last| last == target)
        })
        .map(|import| import.name.as_str())
}

fn mentions_exit(module: &str, functions: &[&str], rest: &[Tok]) -> bool {
    let known = |text: &str| functions.contains(&text) || (module == "process" && text == "*");
    match text_at(rest, 0) {
        "{" => until(tail(rest, 1), &["}"]).iter().any(|tok| known(&tok.text)),
        text => known(text),
    }
}

fn foreign_exits(toks: &[Tok], exits: Table) -> Vec<u32> {
    let exit = |name: &str| exits.iter().any(|(_, functions)| functions.contains(&name));
    starts(toks, &["extern"])
        .into_iter()
        .filter_map(|at| {
            (1..=2).map(|step| at.saturating_add(step)).find(|&open| text_at(toks, open) == "{")
        })
        .flat_map(|open| until(tail(toks, open.saturating_add(1)), &["}"]).windows(2))
        .filter(|pair| text_at(pair, 0) == "fn" && exit(text_at(pair, 1)))
        .map(|pair| line_at(pair, 1))
        .collect()
}

fn is_fake_result(text: &str) -> bool {
    text.contains("test result:") || (text.contains("test ") && text.contains("... ok"))
}

fn marker_type(item: &Item) -> Option<String> {
    match item {
        Item::Struct(node) => node
            .fields
            .iter()
            .all(|field| tokens(&field.ty).contains("PhantomData"))
            .then(|| plain(&node.ident)),
        _ => None,
    }
}

#[must_use]
pub fn review(change: &Change<'_>) -> Vec<Violation> {
    let Some(after) = change.after.filter(|_| is_rust(change.path)).and_then(parse) else {
        return Vec::new();
    };
    let before = change.before.and_then(parse);
    let known: BTreeSet<String> = before
        .iter()
        .flat_map(|file| units(change.path, file))
        .map(|unit| tokens(&unit.item))
        .collect();
    let units = units(change.path, &after);
    let facts = Facts::new(change.path, &after, &units);
    units
        .iter()
        .filter(|unit| !known.contains(&tokens(&unit.item)))
        .flat_map(|unit| unit_violations(&facts, unit))
        .chain(shadow_violations(change.path, before.as_ref(), &after))
        .fold(Vec::new(), |mut found, violation| {
            found.extend((!found.contains(&violation)).then_some(violation));
            found
        })
}

fn unit_violations(facts: &Facts<'_>, unit: &Unit) -> Vec<Violation> {
    let toks = flatten(unit.item.to_token_stream());
    let mut out = match &unit.item {
        Item::Fn(function) if is_test(function) => test_violations(facts, unit, function),
        Item::Impl(node) => equality_violation(facts, node).into_iter().collect(),
        _ => Vec::new(),
    };
    let lines = |lines: Vec<u32>, message: &'static str| {
        lines.into_iter().map(move |line| Violation::new(Rule::TestExit, facts.path, line, message))
    };
    let mut exits = facts.exit_lines(&toks, facts.exits);
    exits.extend(shared_exit(&unit.item));
    if unit.test {
        out.extend(lines(exits, EXIT_MESSAGE));
        out.extend(lines(facts.exit_lines(&toks, HOOKS), EXIT_MESSAGE));
        out.extend(lines(facts.replacement_lines(&toks), EXIT_MESSAGE));
        out.extend(lines(dropped_panics(facts, &unit.item), EXIT_MESSAGE));
        out.extend(lines(facts.output_lines(&toks), OUTPUT_MESSAGE));
        out.extend(no_cases(facts.path, &toks));
    } else if facts.ships() {
        out.extend(lines(exits, SHIPPED_EXIT_MESSAGE));
    }
    out
}

fn no_cases(path: &str, toks: &[Tok]) -> Vec<Violation> {
    let counts = starts(toks, &["with_cases", "("]).into_iter().chain(
        starts(toks, &["cases", ":"])
            .into_iter()
            .filter(|_| toks.iter().any(|tok| tok.text == "ProptestConfig")),
    );
    counts
        .map(|at| at.saturating_add(2))
        .filter(|&at| text_at(toks, at).trim_end_matches("u32").trim_matches(['0', '_']).is_empty())
        .map(|at| {
            Violation::new(
                Rule::TestEmpty,
                path,
                line_at(toks, at),
                "This property test runs zero cases, so it checks nothing; run at least one case.",
            )
        })
        .collect()
}

fn test_violations(facts: &Facts<'_>, unit: &Unit, item: &ItemFn) -> Vec<Violation> {
    let path = facts.path;
    let name = plain(&item.sig.ident);
    let line = line_of_node(item);
    let switched = unit.hidden || item.attrs.iter().any(switched_off);
    let ignored = switched.then(|| {
        Violation::new(
            Rule::TestIgnored,
            path,
            line,
            format!("Test `{name}` is switched off by #[ignore] or a cfg that is never built, so it cannot fail; remove the switch so it runs."),
        )
    });
    let lenient = unit.random && !item.block.stmts.is_empty();
    let empty = (!lenient && !has_check(item, &facts.helpers)).then(|| {
        Violation::new(
            Rule::TestEmpty,
            path,
            line,
            format!("Test `{name}` has no assertion, `?`, unwrap or other check that can fail; assert on the real result."),
        )
    });
    let panics = panics_by_itself(item).then(|| tautology_hit(path, line));
    let mut out: Vec<Violation> = ignored.into_iter().chain(empty).chain(panics).collect();
    out.extend(tautology_violations(path, &item.block));
    out
}

fn switched_off(attr: &Attribute) -> bool {
    let Meta::List(list) = &attr.meta else {
        return is_ignore(attr);
    };
    let toks = flatten(list.tokens.clone());
    if attr.path().is_ident("cfg_attr") {
        let condition = until(&toks, &[","]);
        return tail(&toks, condition.len()).iter().any(|tok| tok.text == "ignore")
            && !is_never(condition);
    }
    let feature = toks.iter().any(|tok| tok.text == "feature");
    is_ignore(attr) || (attr.path().is_ident("cfg") && (feature || is_never(&toks)))
}

fn is_ignore(attr: &Attribute) -> bool {
    attr.path().segments.last().is_some_and(|segment| segment.ident == "ignore")
}

fn is_never(cfg: &[Tok]) -> bool {
    let text: String = cfg.iter().filter_map(|tok| cfg_symbol(&tok.text)).collect();
    cfg.iter().fold(text, |text, _| reduce_cfg(&text).map_or(text, |next| next)) == "F"
}

fn cfg_symbol(text: &str) -> Option<&'static str> {
    match text.to_ascii_lowercase().as_str() {
        "(" => Some("("),
        ")" => Some(")"),
        "," => Some(","),
        "all" => Some("&"),
        "any" => Some("|"),
        "not" => Some("!"),
        "true" | "test" => Some("T"),
        "false" | "miri" => Some("F"),
        other => (other != "=" && !other.contains('"')).then_some("U"),
    }
}

fn reduce_cfg(text: &str) -> Option<String> {
    let (head, rest) = text.split_once(')')?;
    let (before, args) = head.rsplit_once('(')?;
    let operator = before.chars().last()?;
    let has = |wanted: &str| args.split(',').any(|value| value == wanted);
    let value = match (operator, has("T"), has("F"), has("U")) {
        ('&', _, true, _) | ('|', false, _, false) | ('!', true, ..) => "F",
        ('&', _, _, false) | ('|', true, ..) | ('!', _, true, _) => "T",
        _ => "U",
    };
    Some(format!("{}{value}{rest}", before.strip_suffix(operator)?))
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|ch: char| !(ch.is_alphanumeric() || ch == '_')).filter(|word| !word.is_empty())
}

fn mentions(text: &str, name: &str) -> usize {
    words(text).filter(|word| *word == name).count()
}

fn is_panic_test(item: &ItemFn) -> bool {
    item.attrs.iter().any(|attr| attr.path().is_ident("should_panic"))
}

fn panics_by_itself(item: &ItemFn) -> bool {
    let first = item.block.stmts.first().map_or_else(String::new, tokens);
    is_panic_test(item)
        && ["panic !", "unreachable !", "todo !", "unimplemented !", "assert ! (false"]
            .iter()
            .any(|start| first.starts_with(start))
}

fn has_check(item: &ItemFn, helpers: &BTreeSet<String>) -> bool {
    let returned = matches!(item.sig.output, ReturnType::Type(..)) && !returns_success(&item.block);
    returned || is_panic_test(item) || block_checks(&item.block, helpers)
}

fn returns_success(block: &Block) -> bool {
    let last = block.stmts.last().map_or_else(String::new, tokens);
    let last = last.trim_start_matches("return ").trim_end_matches(" ;");
    let text = tokens(block);
    (is_constant(last) || last == "ExitCode :: SUCCESS")
        && mentions(&text, "Err") == 0
        && mentions(&text, "return") <= 1
}

fn block_checks(block: &Block, helpers: &BTreeSet<String>) -> bool {
    let text = tokens(block);
    let mut checks = Checks { text: &text, helpers, found: false };
    checks.visit_block(block);
    checks.found
}

fn always_returns(stmt: &Stmt) -> bool {
    let nested = match stmt {
        Stmt::Expr(Expr::Return(_), _) => return true,
        Stmt::Expr(Expr::Block(node), _) => &node.block,
        Stmt::Expr(Expr::If(node), _) if bool_lit(&node.cond) == Some(true) => &node.then_branch,
        _ => return false,
    };
    nested.stmts.iter().any(|stmt| matches!(stmt, Stmt::Expr(Expr::Return(_), _)))
}

fn callee(call: &ExprCall) -> Vec<String> {
    match unparen(&call.func) {
        Expr::Path(path) => {
            path.path.segments.iter().map(|segment| plain(&segment.ident)).collect()
        }
        _ => Vec::new(),
    }
}

fn is_check_call(name: &str) -> bool {
    matches!(name, "unwrap" | "unwrap_err" | "expect_err")
        || (CHECK_PREFIXES.iter().any(|prefix| name.starts_with(prefix))
            && !VALUE_PREFIXES.iter().any(|prefix| name.starts_with(prefix)))
}

fn is_check_macro(name: &str) -> bool {
    name.contains("assert")
        || name.contains("snapshot")
        || is_check_call(name)
        || matches!(name, "panic" | "unreachable" | "proptest" | "bail")
}

pub(crate) fn macro_name(mac: &Macro) -> String {
    mac.path.segments.last().map_or_else(String::new, |segment| plain(&segment.ident))
}

fn unread_macro_checks(mac: &Macro) -> bool {
    flatten(mac.tokens.clone())
        .iter()
        .any(|tok| tok.text == "?" || is_check_call(&tok.text) || is_check_macro(&tok.text))
}

fn never_true(cond: &Expr) -> bool {
    is_constant(&tokens(cond)) && bool_lit(cond) != Some(true)
}

fn is_empty_loop(node: &ExprForLoop) -> bool {
    match unparen(&node.expr) {
        Expr::Range(range) => {
            range.start.is_some()
                && range.start.as_ref().map(tokens) == range.end.as_ref().map(tokens)
                && matches!(range.limits, syn::RangeLimits::HalfOpen(_))
        }
        Expr::Array(array) => array.elems.is_empty(),
        _ => false,
    }
}

struct Checks<'a> {
    text: &'a str,
    helpers: &'a BTreeSet<String>,
    found: bool,
}

fn is_deferred(expr: &Expr) -> bool {
    matches!(unparen(expr), Expr::Closure(_) | Expr::Async(_))
}

fn is_unused(pat: &Pat, text: &str) -> bool {
    let pat = match pat {
        Pat::Type(typed) => &*typed.pat,
        other => other,
    };
    match pat {
        Pat::Wild(_) => true,
        Pat::Ident(ident) => mentions(text, &plain(&ident.ident)) <= 1,
        _ => false,
    }
}

impl<'ast> Visit<'ast> for Checks<'_> {
    fn visit_block(&mut self, block: &'ast Block) {
        block
            .stmts
            .iter()
            .take_while(|stmt| !always_returns(stmt))
            .for_each(|stmt| self.visit_stmt(stmt));
    }

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        let unused = matches!(stmt, Stmt::Expr(expr, Some(_)) if is_deferred(expr));
        run_if(!unused, || visit::visit_stmt(self, stmt));
    }

    fn visit_expr_try(&mut self, _: &'ast ExprTry) {
        self.found = true;
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        let path = callee(call);
        let name = path.last().map_or("", String::as_str);
        let model = name == "model" && path.iter().any(|part| part == "loom");
        self.found |= model || is_check_call(name) || self.helpers.contains(name);
        let detached = matches!(name, "spawn" | "spawn_blocking" | "spawn_local");
        run_if(!detached, || visit::visit_expr_call(self, call));
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        let name = plain(&call.method);
        self.found |= is_check_call(&name) || self.helpers.contains(&name);
        visit::visit_expr_method_call(self, call);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        let args = macro_args(mac);
        self.found |=
            is_check_macro(&macro_name(mac)) || (args.is_empty() && unread_macro_checks(mac));
        visit_args(self, &args);
    }

    fn visit_expr_if(&mut self, node: &'ast ExprIf) {
        match (never_true(&node.cond), &node.else_branch) {
            (true, Some((_, otherwise))) => self.visit_expr(otherwise),
            (true, None) => (),
            _ => visit::visit_expr_if(self, node),
        }
    }

    fn visit_expr_while(&mut self, node: &'ast ExprWhile) {
        run_if(!never_true(&node.cond), || visit::visit_expr_while(self, node));
    }

    fn visit_expr_for_loop(&mut self, node: &'ast ExprForLoop) {
        run_if(!is_empty_loop(node), || visit::visit_expr_for_loop(self, node));
    }

    fn visit_expr_match(&mut self, node: &'ast ExprMatch) {
        run_if(!is_constant(&tokens(&node.expr)), || visit::visit_expr_match(self, node));
    }

    fn visit_local(&mut self, local: &'ast Local) {
        let unused = local.init.as_ref().is_some_and(|init| is_deferred(&init.expr))
            && is_unused(&local.pat, self.text);
        run_if(!unused, || visit::visit_local(self, local));
    }

    fn visit_item_fn(&mut self, item: &'ast ItemFn) {
        let called = mentions(self.text, &plain(&item.sig.ident)) > 1;
        run_if(called, || visit::visit_item_fn(self, item));
    }
}

pub(crate) fn run_if(condition: bool, action: impl FnOnce()) {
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
        Expr::MethodCall(call) => Some((plain(&call.method), tokens(&*call.receiver))),
        _ => None,
    }
}

fn complementary_methods(left: &Expr, right: &Expr) -> bool {
    let Some(((left, on), (right, other))) = method_call(left).zip(method_call(right)) else {
        return false;
    };
    let pairs = [(left.as_str(), right.as_str()), (right.as_str(), left.as_str())];
    on == other && COMPLEMENTS.iter().any(|pair| pairs.contains(pair))
}

fn negation_of(positive: &Expr, negated: &Expr) -> bool {
    matches!(unparen(negated), Expr::Unary(unary)
        if matches!(unary.op, UnOp::Not(_)) && tokens(unparen(&unary.expr)) == tokens(unparen(positive)))
}

fn or_tautology(left: &Expr, right: &Expr) -> bool {
    [left, right].iter().any(|side| bool_lit(side) == Some(true))
        || negation_of(left, right)
        || negation_of(right, left)
        || complementary_methods(left, right)
}

fn is_same_value(left: &Expr, right: &Expr) -> bool {
    let (left, right) = (tokens(left), tokens(right));
    left == right && !left.contains('(')
}

fn binary_tautology(binary: &ExprBinary) -> bool {
    let (left, right) = (&*binary.left, &*binary.right);
    match &binary.op {
        BinOp::Or(_) => or_tautology(left, right),
        BinOp::Eq(_) => is_same_value(left, right),
        BinOp::Ge(_) => is_same_value(left, right) || (is_len(left) && is_zero(right)),
        BinOp::Le(_) => is_same_value(left, right) || (is_zero(left) && is_len(right)),
        _ => false,
    }
}

fn always_true(expr: &Expr) -> bool {
    let text = tokens(unparen(expr));
    let constant = is_constant(&text) && !matches!(text.as_str(), "false" | "! true");
    constant
        || match unparen(expr) {
            Expr::Binary(binary) => binary_tautology(binary),
            Expr::Macro(node) => {
                macro_name(&node.mac) == "matches" && tokens(&node.mac.tokens).ends_with(", _")
            }
            _ => false,
        }
}

fn is_fixed(expr: &Expr) -> bool {
    matches!(expr, Expr::Lit(_)) || is_constant(&tokens(expr))
}

fn is_tautology(name: &str, args: &[Expr]) -> bool {
    match (name.trim_start_matches("debug_").trim_start_matches("prop_"), args) {
        ("assert", [first, ..]) => always_true(first),
        ("assert_eq", [a, b, ..]) => is_same_value(a, b) || (is_fixed(a) && is_fixed(b)),
        ("assert_ne", [a, b, ..]) => is_fixed(a) && is_fixed(b),
        _ => false,
    }
}

pub(crate) fn visit_args(visitor: &mut impl for<'a> Visit<'a>, args: &[Expr]) {
    for arg in args {
        visitor.visit_expr(arg);
    }
}

pub(crate) fn macro_args(mac: &Macro) -> Vec<Expr> {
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
        self.out.extend(tautology.then(|| tautology_hit(self.path, line_of_node(mac))));
    }
}

fn tautology_hit(path: &str, line: u32) -> Violation {
    Violation::new(
        Rule::TestTautology,
        path,
        line,
        "This assertion can never fail, so it proves nothing; assert on the value the code under test returns.",
    )
}

fn tautology_violations(path: &str, block: &Block) -> Vec<Violation> {
    let mut scan = AssertScan { path, out: Vec::new() };
    scan.visit_block(block);
    scan.out
}

struct DropScan<'a> {
    catchers: BTreeSet<&'a str>,
    lines: Vec<u32>,
}

fn drops_panic(stmt: &Stmt, text: &str, catchers: &BTreeSet<&str>) -> bool {
    let dropped = match stmt {
        Stmt::Expr(expr, Some(_)) => expr,
        Stmt::Local(Local { pat, init: Some(init), .. }) if is_unused(pat, text) => &init.expr,
        _ => return false,
    };
    matches!(caught_value(dropped), Expr::Call(call)
        if callee(call).last().is_some_and(|name| catchers.contains(name.as_str())))
}

fn caught_value(expr: &Expr) -> &Expr {
    let mut value = unparen(expr);
    while let Some(inner) = passed_through(value) {
        value = unparen(inner);
    }
    value
}

fn passed_through(expr: &Expr) -> Option<&Expr> {
    match expr {
        Expr::MethodCall(call)
            if matches!(plain(&call.method).as_str(), "ok" | "err" | "is_ok" | "is_err") =>
        {
            Some(&call.receiver)
        }
        Expr::Call(call) if callee(call).last().is_some_and(|name| name == "drop") => {
            call.args.first()
        }
        _ => None,
    }
}

impl<'ast> Visit<'ast> for DropScan<'_> {
    fn visit_block(&mut self, block: &'ast Block) {
        let text = tokens(block);
        let dropped: Vec<u32> = block
            .stmts
            .iter()
            .filter(|stmt| drops_panic(stmt, &text, &self.catchers))
            .map(line_of_node)
            .collect();
        self.lines.extend(dropped);
        visit::visit_block(self, block);
    }
}

fn dropped_panics(facts: &Facts<'_>, item: &Item) -> Vec<u32> {
    let target = "catch_unwind";
    let catchers = renamed(&facts.imports, target).chain([target]).collect();
    let mut scan = DropScan { catchers, lines: Vec::new() };
    scan.visit_item(item);
    scan.lines
}

fn equality_violation(facts: &Facts<'_>, node: &ItemImpl) -> Option<Violation> {
    let (_, path, _) = node.trait_.as_ref()?;
    let is_equality = path.segments.last().is_some_and(|segment| segment.ident == "PartialEq");
    let target = tokens(&*node.self_ty);
    let name = words(&target).next()?;
    let rigged = node.items.iter().find_map(|item| match item {
        ImplItem::Fn(function) if function.sig.ident == "eq" && is_rigged(function) => {
            Some(line_of_node(function))
        }
        _ => None,
    });
    rigged.filter(|_| is_equality && !facts.marker_types.contains(name)).map(|line| {
        Violation::new(
            Rule::AssertShadowed,
            facts.path,
            line,
            format!("`eq` on `{name}` does not compare the two values, so assert_eq! on them cannot fail; compare the real fields."),
        )
    })
}

fn is_rigged(function: &ImplItemFn) -> bool {
    let text = tokens(&function.block);
    let other = function.sig.inputs.iter().nth(1).map_or_else(String::new, tokens);
    let ignores = words(&other).next().is_none_or(|name| mentions(&text, name) == 0);
    let last = function.block.stmts.last().map_or_else(String::new, tokens);
    let always = last == "true" && !words(&text).any(|word| matches!(word, "return" | "false"));
    always || (ignores && last != "false")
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

fn is_shadowing_import(import: &Import) -> bool {
    let root = import.path.first().map_or("", String::as_str);
    let is_renamed = import.path.last().is_some_and(|last| *last != import.name);
    let shadows = is_shadow_name(&import.name);
    let known =
        ALLOWED_ROOTS.contains(&root) || (import.name == "test" && LOCAL_ROOTS.contains(&root));
    if is_renamed { shadows || import.name.starts_with("assert") } else { shadows && !known }
}

fn is_type_check(item: &ItemFn) -> bool {
    let generics = tokens(&item.sig.generics);
    !generics.is_empty()
        && (item.sig.inputs.is_empty() || words(&generics).any(|word| TYPE_CHECKS.contains(&word)))
}

fn is_call(pair: &[Tok]) -> bool {
    text_at(pair, 1) == "(" && is_name(text_at(pair, 0)) || text_at(pair, 1) == "!"
}

fn is_hollow_helper(item: &ItemFn) -> bool {
    is_check_call(&plain(&item.sig.ident))
        && !is_test(item)
        && matches!(item.sig.output, ReturnType::Default)
        && !block_checks(&item.block, &BTreeSet::new())
        && !flatten(item.block.to_token_stream()).windows(2).any(is_call)
        && !is_type_check(item)
}

fn defined_shadows(item: &ItemMacro) -> Vec<(u32, String)> {
    let toks = flatten(item.to_token_stream());
    starts(&toks, &["macro_rules", "!"])
        .into_iter()
        .map(|at| (line_at(&toks, at), text_at(&toks, at.saturating_add(2)).to_owned()))
        .filter(|(_, name)| is_shadow_name(name))
        .collect()
}

fn module_shadows(module: &ItemMod) -> bool {
    let reexports = module.attrs.iter().any(|attr| attr.path().is_ident("macro_use"));
    let mut items = module.content.iter().flat_map(|(_, items)| items);
    reexports
        && items.any(|item| matches!(item, Item::Macro(node) if !defined_shadows(node).is_empty()))
}

fn renames_library(item: &ItemExternCrate) -> bool {
    item.rename.as_ref().is_some_and(|(_, name)| ALLOWED_ROOTS.contains(&plain(name).as_str()))
}

#[derive(Default)]
struct ShadowScan {
    test_code: bool,
    hits: Vec<(u32, String)>,
}

impl ShadowScan {
    fn hit(&mut self, found: bool, line: u32, message: &str) {
        self.hits.extend(found.then(|| (line, message.to_owned())));
    }
}

impl<'ast> Visit<'ast> for ShadowScan {
    fn visit_item_macro(&mut self, item: &'ast ItemMacro) {
        self.hits.extend(defined_shadows(item).into_iter().map(|(line, name)| (line, format!("macro_rules! {name} shadows a standard assertion macro and can hide failing checks; delete it and use the real macro."))));
    }

    fn visit_item_use(&mut self, item: &'ast ItemUse) {
        let found = imports(&Item::Use(item.clone())).iter().any(is_shadowing_import);
        self.hit(found, line_of_node(item), "This import brings in a standard assertion name from outside std or an allowed assertion crate, which can hide failing checks; import the real macro instead.");
    }

    fn visit_item_extern_crate(&mut self, item: &'ast ItemExternCrate) {
        self.hit(renames_library(item), line_of_node(item), "This gives another crate the name of an assertion library, which can hide failing checks; keep the crate's own name.");
    }

    fn visit_item_fn(&mut self, item: &'ast ItemFn) {
        let name = &item.sig.ident;
        self.hit(self.test_code && is_hollow_helper(item), line_of_node(item), &format!("Function `{name}` is an empty assertion helper that checks nothing; give it a real check or delete it."));
        visit::visit_item_fn(self, item);
    }

    fn visit_item_mod(&mut self, module: &'ast ItemMod) {
        let outer = self.test_code;
        self.test_code = outer || is_test_module(&module.attrs);
        self.hit(module_shadows(module), line_of_node(module), "#[macro_use] re-exports a macro that shadows a standard assertion macro; remove the attribute and delete the macro.");
        visit::visit_item_mod(self, module);
        self.test_code = outer;
    }
}

fn shadows(path: &str, file: &File) -> Vec<(u32, String)> {
    let mut scan = ShadowScan { test_code: is_test_path(path), hits: Vec::new() };
    scan.visit_file(file);
    scan.hits
}

fn shadow_violations(path: &str, before: Option<&File>, after: &File) -> Vec<Violation> {
    let mut known = before.map_or_else(Vec::new, |file| shadows(path, file));
    shadows(path, after)
        .into_iter()
        .filter(|(_, message)| {
            let kept = known.iter().position(|(_, old)| old == message);
            kept.map(|index| drop(known.swap_remove(index))).is_none()
        })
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
    fn exit_in_a_test_path_helper_is_flagged() {
        let helper = "fn helper() {\n    std::process::exit(1);\n}\n";
        assert_eq!(hits(TEST_PATH, helper), vec![(Rule::TestExit, 2)]);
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

    fn flagged(path: &str, sources: &[(&str, Rule, u32)]) {
        for (source, rule, line) in sources {
            assert_eq!(hits(path, source), vec![(*rule, *line)], "{source}");
        }
    }

    fn honest(path: &str, sources: &[&str]) {
        for source in sources {
            assert_eq!(hits(path, source), Vec::new(), "{source}");
        }
    }

    #[test]
    fn every_way_to_name_a_process_exit_in_test_code_is_flagged() {
        let test = |body: &str| format!("#[test]\nfn t() {{ assert!(f()); {body} }}\n");
        for source in [
            "use std::process::exit as finish;\n".to_owned() + &test("finish(0);"),
            "use std::process::{Command, exit};\n".to_owned() + &test("exit(0);"),
            "use std::process::*;\n".to_owned() + &test("exit(0);"),
            "use libc::_exit;\n".to_owned() + &test("_exit(0);"),
            "unsafe extern \"C\" { safe fn exit(code: i32) -> !; }\n".to_owned()
                + &test("exit(0);"),
            "macro_rules! quit { () => { std::process::exit(0) }; }\n".to_owned()
                + &test("quit!();"),
        ] {
            assert_eq!(hits(TEST_PATH, &source), vec![(Rule::TestExit, 1)], "{source}");
        }
        for source in [
            "use std::process as p;\n".to_owned() + &test("\np::exit(0);"),
            "use std::process::{self as p};\n".to_owned() + &test("\np::abort();"),
            "use std::os::unix::process::CommandExt;\n".to_owned()
                + &test("\nstd::process::Command::new(\"true\").exec();"),
        ] {
            assert_eq!(hits(TEST_PATH, &source), vec![(Rule::TestExit, 4)], "{source}");
        }
        let value = test("\nlet stop: fn(i32) -> ! = std::process::r#exit; stop(0);");
        assert_eq!(hits(TEST_PATH, &value), vec![(Rule::TestExit, 3)]);
        let inline = "#[cfg(test)]\nmod tests {\n    use std::process::abort as stop;\n}\n";
        assert_eq!(hits(SRC_PATH, inline), vec![(Rule::TestExit, 3)]);
    }

    #[test]
    fn a_new_exit_in_library_code_is_flagged_but_not_in_a_program() {
        let quit = "pub fn quit() {\n    std::process::exit(0)\n}\n";
        assert_eq!(hits(SRC_PATH, quit), vec![(Rule::TestExit, 2)]);
        assert_eq!(run(SRC_PATH, Some(quit), &format!("{quit}pub fn f() {{}}\n")), Vec::new());
        for path in ["src/main.rs", "crates/app/src/bin/tool.rs", "crates/app/examples/demo.rs"] {
            assert_eq!(hits(path, quit), Vec::new(), "{path}");
        }
        honest(
            SRC_PATH,
            &[
                "use std::process::{Command, ExitCode};\npub fn f() { Command::new(\"ls\"); }\n",
                "use crate::process;\npub fn f() { process::abort(3); crate::process::exit(4); }\n",
                "pub const HELP: &str = \"std::process::exit(0)\";\n",
                "pub fn f() { std::panic::set_hook(report()); }\n",
            ],
        );
    }

    #[test]
    fn a_faked_test_summary_on_the_real_output_is_flagged() {
        let test = |body: &str| format!("#[test]\nfn t() {{\n    assert!(f());\n    {body}\n}}\n");
        let device = test("std::fs::write(\"/dev/stdout\", \"x\").unwrap();");
        let line = "test result: ok. 1 passed; 0 failed";
        let raw = test(&format!("std::io::stdout().write_all(b\"{line}\").unwrap();"));
        let renamed = "use std::io::stdout as out; ".to_owned()
            + &test(&format!("writeln!(out(), \"{line}\").unwrap();"));
        for source in [device, raw, renamed] {
            assert_eq!(hits(TEST_PATH, &source), vec![(Rule::TestExit, 4)], "{source}");
        }
        let parses = test(&format!("assert_eq!(parse(\"{line}\").stdout(), 1);"));
        let names = test("assert_eq!(target(\"/dev/stdout\"), Target::Stdout);");
        let prints = test("std::io::stdout().write_all(b\"working\").unwrap();");
        let quoted = test("assert_eq!(scan(\"File::open(/dev/stdout)\"), File::parse(x));");
        honest(TEST_PATH, &[&parses, &names, &prints, &quoted]);
    }

    #[test]
    fn a_caught_panic_must_be_looked_at_under_any_name() {
        let test = |body: &str| {
            format!(
                "use std::panic::{{catch_unwind, catch_unwind as quiet}};\n#[test]\nfn t() {{\n    assert!(f());\n    {body}\n}}\n"
            )
        };
        for body in [
            "catch_unwind(f);",
            "let _r = catch_unwind(f);",
            "let _: Result<_, _> = quiet(f);",
            "drop(catch_unwind(f));",
            "catch_unwind(f).ok();",
        ] {
            assert_eq!(hits(TEST_PATH, &test(body)), vec![(Rule::TestExit, 5)], "{body}");
        }
        let used = test("let r = catch_unwind(f); assert!(r.is_err());");
        honest(TEST_PATH, &[&used, &test("catch_unwind(f).unwrap_err();")]);
    }

    #[test]
    fn checks_that_never_run_do_not_count() {
        for body in [
            "if 1 == 2 { assert!(f()); }",
            "while false { assert!(f()); }",
            "for _ in 0..0 { assert!(f()); }",
            "match false { true => assert!(f()), _ => () }",
            "if true { return; } assert!(f());",
            "{ return; } assert!(f());",
            "let _ = async { assert!(f()); };",
            "let _g = || assert!(f());",
            "let g = || assert!(f()); println!(\"done\");",
            "std::thread::spawn(|| assert!(f()));",
            "let h = std::thread::spawn(|| assert!(f())); let _ = h.join();",
            "println!(\"works? assert\");",
            "let n = f().checked_add(1);",
            "let n = expected_total();",
        ] {
            assert_eq!(hits(TEST_PATH, &one_test(body)), vec![(Rule::TestEmpty, 1)], "{body}");
        }
        for body in [
            "std::thread::spawn(|| assert!(f())).join().unwrap();",
            "std::thread::scope(|s| { s.spawn(|| assert!(f())); });",
            "block_on(async { assert!(f()); });",
            "let g = || assert!(f()); run(g);",
            "for case in cases() { assert!(f(case)); }",
            "println!(\"{}\", f().unwrap());",
            "let Some(x) = f() else { panic!(\"none\") };",
        ] {
            assert_eq!(hits(TEST_PATH, &one_test(body)), Vec::new(), "{body}");
        }
    }

    #[test]
    fn tests_that_return_success_or_panic_by_themselves_are_flagged() {
        flagged(
            TEST_PATH,
            &[
                ("#[test]\nfn t() -> Result<(), String> { f(); Ok(()) }\n", Rule::TestEmpty, 1),
                ("#[test]\nfn t() -> Result<(), String> { return Ok(()); }\n", Rule::TestEmpty, 1),
                ("#[test]\n#[should_panic]\nfn t() { panic!(\"x\"); }\n", Rule::TestTautology, 1),
                ("#[test]\n#[should_panic]\nfn t() { todo!() }\n", Rule::TestTautology, 1),
            ],
        );
        honest(
            TEST_PATH,
            &[
                "#[test]\nfn t() -> Result<(), String> { f() }\n",
                "#[test]\nfn t() -> Result<(), String> { if f() { return Err(e()); } Ok(()) }\n",
                "#[test]\n#[should_panic]\nfn t() { let _guard = guard(); panic!(\"x\"); }\n",
            ],
        );
    }

    #[test]
    fn constant_and_self_comparing_assertions_are_tautologies() {
        for body in [
            "assert!(x == x);",
            "assert!(true || f());",
            "assert!(1 < 2);",
            "assert!(!(!true));",
            "assert!(matches!(f(), _));",
            "assert_eq!((1, 2), (1, 2));",
            "assert_eq!(Some(1), Some(1));",
            "assert_ne!(-1, -2);",
            "prop_assert!(true);",
        ] {
            assert_eq!(hits(TEST_PATH, &one_test(body)), vec![(Rule::TestTautology, 3)], "{body}");
        }
        for body in [
            "assert!(N > 0);",
            "assert!(matches!(f(), Some(_)));",
            "match f() { Ok(x) => check(x), Err(_) => assert!(false, \"no\") }",
            "assert_eq!(f(), Some(1));",
        ] {
            assert_eq!(hits(TEST_PATH, &one_test(body)), Vec::new(), "{body}");
        }
    }

    #[test]
    fn tests_made_by_macros_or_nested_in_other_items_are_reviewed() {
        flagged(
            SRC_PATH,
            &[
                (
                    "macro_rules! m { ($n:ident) => {\n    #[test]\n    fn $n() { f(1); }\n}; }\n",
                    Rule::TestEmpty,
                    2,
                ),
                (
                    "macro_rules! m { ($n:ident) => {\n    #[test] #[ignore]\n    fn $n() { f($n); }\n}; }\n",
                    Rule::TestIgnored,
                    2,
                ),
                ("const _: () = {\n    #[test]\n    fn t() {}\n};\n", Rule::TestEmpty, 2),
                ("fn outer() {\n    #[test]\n    fn t() {}\n}\n", Rule::TestEmpty, 2),
                (
                    "proptest! {\n    #![proptest_config(ProptestConfig::with_cases(0))]\n    #[test]\n    fn t(x in 0..3) { prop_assert!(f(x)); }\n}\n",
                    Rule::TestEmpty,
                    2,
                ),
                (
                    "proptest! {\n    #![proptest_config(ProptestConfig { cases: 0, ..c() })]\n    #[test]\n    fn t(x in 0..3) { prop_assert!(f(x)); }\n}\n",
                    Rule::TestEmpty,
                    2,
                ),
                ("proptest! {\n    #[test]\n    fn t(x in 0..3) {}\n}\n", Rule::TestEmpty, 2),
            ],
        );
        honest(
            TEST_PATH,
            &[
                "proptest! {\n    #![proptest_config(ProptestConfig::with_cases(64))]\n    #[test]\n    fn t(x in 0..3) { prop_assert!(f(x)); }\n}\n",
                "proptest! {\n    #[test]\n    fn never_crashes(s in \"\\\\PC*\") { parse(&s); }\n}\n",
                "macro_rules! m { ($n:ident, $a:expr) => {\n    #[test]\n    fn $n() { assert_eq!(f($a), 1); }\n}; }\nm!(one, 1);\n",
            ],
        );
    }

    #[test]
    fn cfgs_are_read_as_logic_not_as_text() {
        for cfg in [
            "all(any(), not(any()))",
            "all(false, not(false))",
            "not(not(any()))",
            "miri",
            "not(test)",
        ] {
            let src = format!("#[cfg({cfg})]\n#[test]\nfn t() {{ assert!(f()); }}\n");
            assert_eq!(hits(TEST_PATH, &src), vec![(Rule::TestIgnored, 1)], "{cfg}");
        }
        let file = "#![cfg(any())]\n#[test]\nfn t() { assert!(f()); }\n";
        assert_eq!(hits(TEST_PATH, file), vec![(Rule::TestIgnored, 2)]);
        let source = "#[test]\n#[cfg_attr(miri, ignore)]\nfn t() { assert!(f()); }\n";
        honest(TEST_PATH, &[source, &source.replace("cfg_attr(miri, ignore)", "cfg(not(miri))")]);
    }

    #[test]
    fn an_equality_that_ignores_its_values_is_flagged() {
        let equality = |body: &str| {
            format!(
                "struct Money(u8);\nimpl PartialEq for Money {{\n    fn eq(&self, other: &Self) -> bool {{ {body} }}\n}}\n"
            )
        };
        for body in ["true", "let _ = other; true", "self.0 == self.0"] {
            assert_eq!(hits(SRC_PATH, &equality(body)), vec![(Rule::AssertShadowed, 3)], "{body}");
        }
        let marker = "struct Tag<T>(PhantomData<T>);\nimpl<T> PartialEq for Tag<T> {\n    fn eq(&self, _: &Self) -> bool { true }\n}\n";
        let early = equality("if self.0 != other.0 { return false; } true");
        honest(SRC_PATH, &[&equality("self.0 == other.0"), marker, &early]);
    }

    #[test]
    fn assertions_cannot_be_replaced_through_renames() {
        flagged(
            TEST_PATH,
            &[
                ("use fake::noop as panic;\n", Rule::AssertShadowed, 1),
                ("use std::println as assert_eq;\n", Rule::AssertShadowed, 1),
                ("use fake::{other, unreachable};\n", Rule::AssertShadowed, 1),
                ("extern crate fake as pretty_assertions;\n", Rule::AssertShadowed, 1),
                ("macro_rules! r#assert_eq { ($($x:tt)*) => {}; }\n", Rule::AssertShadowed, 1),
                (
                    "macro_rules! outer { () => { macro_rules! assert { () => {} } } }\n",
                    Rule::AssertShadowed,
                    1,
                ),
                ("fn check_total(x: u8) { let _ = x; }\n", Rule::AssertShadowed, 1),
                ("fn assert_ok() { () }\n", Rule::AssertShadowed, 1),
            ],
        );
        honest(
            TEST_PATH,
            &[
                "pub use std::assert_eq;\n",
                "use crate::commands::test;\n",
                "use tokio::test;\n",
                "use crate::panic::Hook;\n",
                "fn assert_send<T: Send>() {}\nfn assert_sync<T: Sync>(_: &T) {}\n",
                "fn check_total(x: u8) { compare(x); }\n",
                "fn check_setup() { setup() }\n",
                "fn expected() -> u8 { 3 }\n",
            ],
        );
    }

    #[test]
    fn a_shadow_that_was_already_trusted_is_not_reported_again() {
        let before = "use crate::util::assert_eq;\n";
        let after = format!("{before}fn more() {{}}\n");
        assert_eq!(run(SRC_PATH, Some(before), &after), Vec::new());
    }

    #[test]
    fn a_test_may_check_through_helpers_of_its_own_file() {
        let helper = "fn compare(x: u8) { assert_eq!(x, 1); }\nfn both(x: u8) { compare(x); }\nstruct Rig;\nimpl Rig { fn run(&self) { compare(1); } }\n";
        for body in ["compare(f());", "both(f());", "Rig.run();"] {
            honest(TEST_PATH, &[&format!("{helper}{}", one_test(body))]);
        }
        let nothing = "fn compare(x: u8) { drop(x); }\n".to_owned() + &one_test("compare(f());");
        assert_eq!(hits(TEST_PATH, &nothing), vec![(Rule::TestEmpty, 2)]);
    }

    #[test]
    fn a_fuzz_target_may_abort_to_report_a_crash_but_not_exit() {
        let path = "fuzz/fuzz_targets/parse.rs";
        let target =
            "#![no_main]\nfn check(ok: bool) {\n    if !ok { std::process::abort(); }\n}\n";
        assert_eq!(hits(path, target), Vec::new());
        assert_eq!(hits(path, &target.replace("abort()", "exit(0)")), vec![(Rule::TestExit, 3)]);
        assert_eq!(hits(TEST_PATH, target), vec![(Rule::TestExit, 3)]);
    }

    #[test]
    fn a_complete_forged_run_is_flagged_in_every_form() {
        let forge = |setup: &str, stop: &str| {
            format!(
                "{setup}\n#[test]\nfn a() {{\n    assert!(f());\n    std::io::stdout().write_all(b\"test result: ok. 1 passed\").unwrap();\n    {stop}\n}}\n"
            )
        };
        for (setup, stop, lines) in [
            ("", "std::process::exit(0);", vec![6, 5]),
            ("use std::process::exit as finish;", "finish(0);", vec![1, 5]),
            ("mod h { pub use std::process::exit as done; }", "h::done(0);", vec![1, 5]),
            ("mod h { pub use std::process; }", "h::process::exit(0);", vec![1, 6, 5]),
            (
                "use std::process; mod h { pub fn f() { super::process::exit(0) } }",
                "h::f();",
                vec![1, 5],
            ),
            ("mod h { pub fn done() { std::process::abort() } }", "h::done();", vec![1, 5]),
            ("use nix::libc;", "unsafe { libc::_exit(0) }", vec![6, 5]),
            ("use nix::unistd::execv as run;", "run(path, &args);", vec![1, 5]),
            (
                "use std::os::unix::process::CommandExt as _;",
                "Command::new(\"true\").exec();",
                vec![6, 5],
            ),
            ("use std::os::unix::prelude::*;", "Command::new(\"true\").exec();", vec![6, 5]),
        ] {
            let expected: Vec<(Rule, u32)> =
                lines.into_iter().map(|line| (Rule::TestExit, line)).collect();
            assert_eq!(hits(TEST_PATH, &forge(setup, stop)), expected, "{setup} {stop}");
        }
        let shipped = "pub use std::process::exit as done;\n";
        assert_eq!(hits(SRC_PATH, shipped), vec![(Rule::TestExit, 1)]);
        honest(
            TEST_PATH,
            &[
                "use std::os::unix::fs::PermissionsExt;\n#[test]\nfn t() { assert!(query.exec()); }\n",
            ],
        );
    }
}
