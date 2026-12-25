use crate::{
    Change, Rule, Violation,
    source::{
        is_rust, is_test_attribute, is_test_module, is_test_path, line_of, line_of_node, parse,
        tokens,
    },
};
use proc_macro2::{Group, Literal, TokenStream, TokenTree};
use std::{path::Path, str::FromStr};
use syn::{
    AttrStyle, Attribute, BinOp, Block, Expr, ExprBinary, ExprCall, ExprLit, ExprMethodCall,
    ImplItemFn, ItemFn, ItemMod, Lit, LitStr, Macro, Meta, Token, punctuated::Punctuated,
    visit::Visit,
};

const WINDOW: usize = 5;
const TEST_FOLDERS: &[&str] = &["tests", "benches", "examples", "fixtures", "fuzz", "verification"];
const HARNESS: &[&str] = &[
    "RUST_TEST_THREADS",
    "RUST_TEST_NOCAPTURE",
    "RUST_TEST_SHUFFLE",
    "NEXTEST",
    "CARGO_TARGET_TMPDIR",
    "CARGO_MUTANTS",
    "CI",
    "GITHUB_ACTIONS",
];
const HARNESS_PREFIX: &[&str] =
    &["NEXTEST_", "CARGO_BIN_EXE_", "CARGO_MUTANTS_", "INSTA_", "PROPTEST_", "KANI"];
const HARNESS_FLAGS: &[&str] = &["--test", "--nocapture", "--test-threads"];
const HIDDEN: &[(u32, u32)] = &[
    (0x202A, 0x202E),
    (0x2066, 0x2069),
    (0x200B, 0x200F),
    (0x2060, 0x2064),
    (0xFEFF, 0xFEFF),
    (0xAD, 0xAD),
    (0x34F, 0x34F),
    (0x61C, 0x61C),
    (0x115F, 0x1160),
    (0x3164, 0x3164),
    (0xFFA0, 0xFFA0),
    (0xE0000, 0xE007F),
];
const VARIATION: &[(u32, u32)] = &[(0xFE00, 0xFE0F), (0xE0100, 0xE01EF)];

#[must_use]
pub fn review(change: &Change<'_>) -> Vec<Violation> {
    change.after.map_or_else(Vec::new, |text| review_text(change.path, text))
}

fn review_text(path: &str, text: &str) -> Vec<Violation> {
    let toml = Path::new(path).extension().is_some_and(|ext| ext == "toml");
    match (is_rust(path), toml) {
        (true, _) => rust_checks(path, text),
        (false, true) => hidden_text(path, text),
        (false, false) => Vec::new(),
    }
}

fn rust_checks(path: &str, text: &str) -> Vec<Violation> {
    let clean = strip_hidden(text);
    [hidden_text(path, text), odd_identifiers(path, &clean), hidden_source(path, &clean)].concat()
}

fn in_ranges(c: char, ranges: &[(u32, u32)]) -> bool {
    ranges.iter().any(|&(lo, hi)| (lo..=hi).contains(&u32::from(c)))
}

fn strip_hidden(text: &str) -> String {
    text.chars().filter(|&c| !in_ranges(c, HIDDEN) && !in_ranges(c, VARIATION)).collect()
}

fn reported(c: char, index: usize, prev: Option<char>) -> bool {
    if in_ranges(c, VARIATION) {
        prev.is_some_and(|p| p.is_ascii())
    } else {
        in_ranges(c, HIDDEN) && !(index == 0 && u32::from(c) == 0xFEFF)
    }
}

type Scanned = (u32, Option<char>, Vec<Violation>);

fn hidden_text(path: &str, text: &str) -> Vec<Violation> {
    let start: Scanned = (1, None, Vec::new());
    text.chars().enumerate().fold(start, |acc, (index, c)| hidden_step(path, acc, index, c)).2
}

fn hidden_step(path: &str, acc: Scanned, index: usize, c: char) -> Scanned {
    let (line, prev, mut found) = acc;
    let message = format!(
        "invisible or reordering character U+{:04X} hides code from reviewers; delete it",
        u32::from(c)
    );
    found.extend(
        reported(c, index, prev).then(|| Violation::new(Rule::HiddenText, path, line, message)),
    );
    (line.saturating_add(u32::from(c == '\n')), Some(c), found)
}

#[derive(Debug)]
enum Tok {
    Id(String),
    P(char),
    Open,
    Close,
    Str(String),
    Other,
}

#[derive(Debug)]
struct Flat {
    tok: Tok,
    line: u32,
}

enum Step {
    Tree(TokenTree),
    Close,
}

fn push_reversed(stack: &mut Vec<Step>, stream: TokenStream) {
    let mut trees: Vec<Step> = stream.into_iter().map(Step::Tree).collect();
    trees.reverse();
    stack.extend(trees);
}

fn str_token(lit: &Literal) -> Tok {
    syn::parse_str::<LitStr>(&lit.to_string()).map_or(Tok::Other, |text| Tok::Str(text.value()))
}

fn leaf(tree: TokenTree) -> Flat {
    let line = line_of(tree.span());
    let tok = match tree {
        TokenTree::Ident(id) => Tok::Id(id.to_string()),
        TokenTree::Punct(p) => Tok::P(p.as_char()),
        TokenTree::Literal(lit) => str_token(&lit),
        TokenTree::Group(_) => Tok::Other,
    };
    Flat { tok, line }
}

fn open_group(stack: &mut Vec<Step>, out: &mut Vec<Flat>, group: &Group) {
    out.push(Flat { tok: Tok::Open, line: line_of(group.span_open()) });
    stack.push(Step::Close);
    push_reversed(stack, group.stream());
}

fn expand(stack: &mut Vec<Step>, out: &mut Vec<Flat>, step: Step) {
    match step {
        Step::Close => out.push(Flat { tok: Tok::Close, line: 0 }),
        Step::Tree(TokenTree::Group(group)) => open_group(stack, out, &group),
        Step::Tree(tree) => out.push(leaf(tree)),
    }
}

fn flatten(stream: TokenStream) -> Vec<Flat> {
    let mut stack = Vec::new();
    let mut out = Vec::new();
    push_reversed(&mut stack, stream);
    while let Some(step) = stack.pop() {
        expand(&mut stack, &mut out, step);
    }
    out
}

fn padding() -> impl Iterator<Item = Flat> {
    (0..WINDOW).map(|_| Flat { tok: Tok::Other, line: 0 })
}

fn flatten_text(clean: &str) -> Vec<Flat> {
    TokenStream::from_str(clean).map_or_else(
        |_| Vec::new(),
        |stream| flatten(stream).into_iter().chain(padding()).collect(),
    )
}

fn wrapped(name: &str, line: u32, body: TokenStream) -> Vec<Flat> {
    let head = [Tok::Id(name.to_owned()), Tok::P('!'), Tok::Open].map(|tok| Flat { tok, line });
    let close = [Flat { tok: Tok::Close, line }];
    head.into_iter().chain(flatten(body)).chain(close).chain(padding()).collect()
}

fn odd_identifiers(path: &str, clean: &str) -> Vec<Violation> {
    let flats = flatten_text(clean);
    flats.iter().filter_map(|flat| odd_identifier(path, flat)).collect()
}

fn odd_identifier(path: &str, flat: &Flat) -> Option<Violation> {
    match &flat.tok {
        Tok::Id(name) => name.chars().find(|c| !c.is_ascii()).map(|c| {
            let message = format!(
                "identifier contains non-ASCII character U+{:04X}; spell it with ASCII letters",
                u32::from(c)
            );
            Violation::new(Rule::HiddenText, path, flat.line, message)
        }),
        _ => None,
    }
}

fn components(path: &str) -> Vec<&str> {
    path.split('/').filter(|part| !part.is_empty() && *part != ".").collect()
}

fn folder_names(path: &str) -> Vec<&str> {
    let mut parts = components(path);
    parts.truncate(parts.len().saturating_sub(1));
    parts
}

fn step(level: usize, part: &str) -> Option<usize> {
    match part {
        ".." => level.checked_sub(1),
        _ => Some(level.saturating_add(1)),
    }
}

fn climbs_out(depth: usize, text: &str) -> bool {
    components(text).into_iter().try_fold(depth, step).is_none()
}

fn escape_reason(text: &str, depth: usize) -> Option<&'static str> {
    let rs = Path::new(text).extension().is_some_and(|ext| ext == "rs");
    match (rs, text.starts_with('/'), text.contains("target/"), climbs_out(depth, text)) {
        (true, false, false, false) => None,
        (false, _, _, _) => Some("does not name a .rs file"),
        (_, true, _, _) => Some("is absolute"),
        (_, _, true, _) => Some("goes through a target folder"),
        _ => Some("climbs out of the repository"),
    }
}

fn target_under_src(path: &str) -> bool {
    let parts = components(path);
    let src = parts.iter().position(|part| *part == "src");
    let target = parts.iter().position(|part| *part == "target");
    matches!((src, target), (Some(s), Some(t)) if s < t)
}

fn hidden_source(path: &str, clean: &str) -> Vec<Violation> {
    let mut scan = Scan { path, depth: folder_names(path).len(), scope: 0, found: Vec::new() };
    let message = "this file sits inside a target folder under src, which scanners skip; move it out of target";
    scan.report(target_under_src(path), Rule::HiddenSource, 0, message);
    match parse(clean) {
        Some(file) => scan.visit_file(&file),
        None => scan_tokens(&mut scan, &flatten_text(clean)),
    }
    scan.found
}

fn path_names(path: &syn::Path) -> String {
    path.segments.iter().map(|segment| segment.ident.to_string()).collect::<Vec<_>>().join("::")
}

fn names_end(path: &syn::Path, want: &str) -> bool {
    let joined = path_names(path);
    joined == want || joined.ends_with(&format!("::{want}"))
}

fn str_of(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Lit(ExprLit { lit: Lit::Str(text), .. }) => Some(text.value()),
        _ => None,
    }
}

fn harness_var(name: &str, path: &str) -> bool {
    let titania_crate = folder_names(path).iter().any(|folder| folder.starts_with("titania"));
    HARNESS.contains(&name)
        || HARNESS_PREFIX.iter().any(|prefix| name.starts_with(*prefix))
        || (name.starts_with("TITANIA_") && !titania_crate)
}

fn feature_exempt(path: &str, args: &str) -> bool {
    components(path).contains(&"fixtures")
        || (args.contains("rustc_private")
            && folder_names(path).iter().any(|folder| folder.ends_with("-dylint")))
}

fn name_reason(path: &str, name: &str, args: &str) -> Option<&'static str> {
    match name {
        "automatically_derived" => {
            Some("hand-written automatically_derived hides generated code from review; delete it")
        }
        "rustfmt::skip" => Some("rustfmt::skip hides code from formatting checks; delete it"),
        "mutants::skip" => Some("mutants::skip hides code from mutation testing; delete it"),
        "coverage" if args.contains("off") => {
            Some("coverage(off) hides code from coverage checks; delete it")
        }
        "feature" if !feature_exempt(path, args) => {
            Some("feature gates are not allowed here; delete the attribute")
        }
        "warn" if !args.contains("rustdoc") => {
            Some("warn lowers a deny lint to a warning; use deny or delete it")
        }
        _ if name.starts_with("clippy::") => {
            Some("clippy:: tool attributes change lint settings inside code; delete it")
        }
        _ => None,
    }
}

fn is_thread_current(expr: &Expr) -> bool {
    match expr {
        Expr::Call(call) => {
            matches!(&*call.func, Expr::Path(func) if names_end(&func.path, "thread::current"))
        }
        _ => false,
    }
}

struct Scan<'a> {
    path: &'a str,
    depth: usize,
    scope: usize,
    found: Vec<Violation>,
}

impl Scan<'_> {
    fn report(&mut self, hit: bool, rule: Rule, line: u32, message: impl Into<String>) {
        let path = self.path;
        self.found.extend(hit.then(|| Violation::new(rule, path, line, message)));
    }

    fn production(&self) -> bool {
        self.scope == 0
            && !is_test_path(self.path)
            && components(self.path).last() != Some(&"build.rs")
    }

    fn enter(&mut self, test: bool) {
        self.scope = self.scope.saturating_add(usize::from(test));
    }

    fn leave(&mut self, test: bool) {
        self.scope = self.scope.saturating_sub(usize::from(test));
    }
}

fn scan_tokens(scan: &mut Scan<'_>, toks: &[Flat]) {
    for window in toks.windows(WINDOW) {
        check_window(scan, window);
    }
}

fn check_window(scan: &mut Scan<'_>, window: &[Flat]) {
    let [first, second, third, fourth, fifth] = window else { return };
    let line = first.line;
    match (&first.tok, &second.tok, &third.tok, &fourth.tok, &fifth.tok) {
        (Tok::Id(name), Tok::P('!'), Tok::Open, Tok::Str(text), Tok::Close) => {
            literal_macro(scan, line, name, text);
        }
        (Tok::Id(name), Tok::P('!'), Tok::Open, _, _) if name == "include" => {
            include(scan, line, None);
        }
        (Tok::P('#'), Tok::Open, Tok::Id(name), _, _)
        | (Tok::P('#'), Tok::P('!'), Tok::Open, Tok::Id(name), _)
            if matches!(name.as_str(), "allow" | "expect") && !is_test_path(scan.path) =>
        {
            let message = format!(
                "{name} written inside a macro hides lints from review; delete the attribute"
            );
            scan.report(true, Rule::Suppression, line, message);
        }
        _ => {}
    }
}

fn literal_macro(scan: &mut Scan<'_>, line: u32, name: &str, text: &str) {
    match name {
        "include" => include(scan, line, Some(text)),
        "env" | "option_env" => check_env(scan, line, text),
        _ => {}
    }
}

fn include(scan: &mut Scan<'_>, line: u32, literal: Option<&str>) {
    let reason = match literal {
        None => Some("takes a generated path"),
        Some(text) => escape_reason(text, scan.depth),
    };
    let message = format!(
        "include! {}; use a plain string literal ending in .rs inside the repository",
        reason.map_or("", |text| text)
    );
    scan.report(reason.is_some(), Rule::HiddenSource, line, message);
}

fn check_env(scan: &mut Scan<'_>, line: u32, name: &str) {
    let hit = scan.production() && harness_var(name, scan.path);
    let message = format!(
        "production code reads {name} to learn it runs under a test harness; remove that check"
    );
    scan.report(hit, Rule::TestDetection, line, message);
}

fn check_module(scan: &mut Scan<'_>, module: &ItemMod) {
    let hit = module.ident == "target" && scan.production();
    scan.report(
        hit,
        Rule::HiddenSource,
        line_of_node(module),
        "a module named target is skipped by scanners; rename it",
    );
}

fn check_exe(scan: &mut Scan<'_>, line: u32, block: &Block) {
    let probe = probe_block(block);
    let hit = scan.production() && probe.exe && probe.literal;
    let message =
        "current_exe next to a deps or test string detects the test harness; remove that branch";
    scan.report(hit, Rule::TestDetection, line, message);
}

fn check_path(scan: &mut Scan<'_>, meta: &Meta, line: u32) {
    let literal = match meta {
        Meta::NameValue(pair) => str_of(&pair.value),
        _ => None,
    };
    let Some(literal) = literal else { return };
    let folder =
        scan.production() && components(&literal).iter().any(|part| TEST_FOLDERS.contains(part));
    let folder_reason =
        folder.then_some("loads production code from a test, bench, example or fixture folder");
    if let Some(reason) = escape_reason(&literal, scan.depth).or(folder_reason) {
        let message = format!(
            "module path {literal:?} {reason}; keep module files under src, named from this file"
        );
        scan.report(true, Rule::HiddenSource, line, message);
    }
}

fn check_attr(scan: &mut Scan<'_>, meta: &Meta, line: u32) {
    let name = path_names(meta.path());
    if name == "path" {
        check_path(scan, meta, line);
    } else if let Some(reason) = name_reason(scan.path, &name, &tokens(meta)) {
        scan.report(true, Rule::Suppression, line, reason);
    }
}

fn check_cfg_arg(scan: &mut Scan<'_>, meta: &Meta, index: usize, inner: bool, line: u32) {
    let name = path_names(meta.path());
    let positional = name == "allow" && (index >= 2 || inner);
    if name == "cfg_attr" || name == "expect" || positional {
        let message =
            "cfg_attr that nests or sets allow or expect hides lints from review; delete it";
        scan.report(true, Rule::Suppression, line, message);
    } else {
        check_attr(scan, meta, line);
    }
}

fn check_attribute(scan: &mut Scan<'_>, attr: &Attribute) {
    let line = line_of_node(attr);
    check_attr(scan, &attr.meta, line);
    if attr.path().is_ident("cfg_attr") {
        check_cfg(scan, attr, line);
    }
}

fn check_cfg(scan: &mut Scan<'_>, attr: &Attribute, line: u32) {
    let inner = matches!(attr.style, AttrStyle::Inner(_));
    let args = attr.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated);
    for (index, meta) in args.into_iter().flatten().enumerate().skip(1) {
        check_cfg_arg(scan, &meta, index, inner, line);
    }
}

fn check_call(scan: &mut Scan<'_>, call: &ExprCall) {
    let reads = match &*call.func {
        Expr::Path(func) => {
            names_end(&func.path, "env::var") || names_end(&func.path, "env::var_os")
        }
        _ => false,
    };
    let name = call.args.first().and_then(str_of);
    if let (true, Some(name)) = (reads, name) {
        check_env(scan, line_of_node(call), &name);
    }
}

fn check_thread_name(scan: &mut Scan<'_>, call: &ExprMethodCall) {
    let hit = call.method == "name" && is_thread_current(&call.receiver) && scan.production();
    let message = "thread::current().name() reveals the test runner's threads; remove it from production code";
    scan.report(hit, Rule::TestDetection, line_of_node(call), message);
}

fn check_harness_flag(scan: &mut Scan<'_>, binary: &ExprBinary) {
    let equality = matches!(binary.op, BinOp::Eq(_) | BinOp::Ne(_));
    let flag = [str_of(&binary.left), str_of(&binary.right)]
        .into_iter()
        .flatten()
        .any(|text| HARNESS_FLAGS.contains(&text.as_str()));
    let message =
        "comparing an argument with a test-runner flag detects the test harness; remove the branch";
    scan.report(
        equality && flag && scan.production(),
        Rule::TestDetection,
        line_of_node(binary),
        message,
    );
}

fn check_macro(scan: &mut Scan<'_>, mac: &Macro) {
    let name =
        mac.path.segments.last().map_or_else(String::new, |segment| segment.ident.to_string());
    let toks = wrapped(&name, line_of_node(mac), mac.tokens.clone());
    scan_tokens(scan, &toks);
}

#[derive(Default)]
struct ExeProbe {
    exe: bool,
    literal: bool,
}

fn probe_block(block: &Block) -> ExeProbe {
    let mut probe = ExeProbe::default();
    probe.visit_block(block);
    probe
}

fn calls_current_exe(call: &ExprCall) -> bool {
    match &*call.func {
        Expr::Path(func) => {
            func.path.segments.last().is_some_and(|segment| segment.ident == "current_exe")
        }
        _ => false,
    }
}

impl<'ast> Visit<'ast> for ExeProbe {
    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        self.exe |= calls_current_exe(call);
        syn::visit::visit_expr_call(self, call);
    }

    fn visit_lit_str(&mut self, lit: &'ast LitStr) {
        let text = lit.value();
        self.literal |= text.contains("deps") || text.contains("test");
    }
}

impl<'ast> Visit<'ast> for Scan<'_> {
    fn visit_item_mod(&mut self, module: &'ast ItemMod) {
        check_module(self, module);
        let test = is_test_module(&module.attrs);
        self.enter(test);
        syn::visit::visit_item_mod(self, module);
        self.leave(test);
    }

    fn visit_item_fn(&mut self, function: &'ast ItemFn) {
        let test = function.attrs.iter().any(is_test_attribute);
        self.enter(test);
        check_exe(self, line_of_node(function), &function.block);
        syn::visit::visit_item_fn(self, function);
        self.leave(test);
    }

    fn visit_impl_item_fn(&mut self, method: &'ast ImplItemFn) {
        let test = method.attrs.iter().any(is_test_attribute);
        self.enter(test);
        check_exe(self, line_of_node(method), &method.block);
        syn::visit::visit_impl_item_fn(self, method);
        self.leave(test);
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        check_call(self, call);
        syn::visit::visit_expr_call(self, call);
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        check_thread_name(self, call);
        syn::visit::visit_expr_method_call(self, call);
    }

    fn visit_expr_binary(&mut self, binary: &'ast ExprBinary) {
        check_harness_flag(self, binary);
        syn::visit::visit_expr_binary(self, binary);
    }

    fn visit_attribute(&mut self, attr: &'ast Attribute) {
        check_attribute(self, attr);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        check_macro(self, mac);
    }
}

#[cfg(test)]
mod tests {
    use super::review;
    use crate::{Change, Rule};

    const SRC: &str = "crates/app/src/lib.rs";

    fn found(path: &str, text: &str) -> Vec<(Rule, u32)> {
        review(&Change { path, before: None, after: Some(text) })
            .into_iter()
            .map(|v| (v.rule, v.line))
            .collect()
    }

    #[test]
    fn zero_width_space_in_code_is_reported_on_its_line() {
        assert_eq!(
            found(SRC, "fn a() {\n    let x\u{200B} = 1;\n}\n"),
            vec![(Rule::HiddenText, 2)]
        );
    }

    #[test]
    fn bidi_override_inside_a_string_is_reported() {
        assert_eq!(
            found(SRC, "fn a() -> &'static str {\n    \"a\u{202E}b\"\n}\n"),
            vec![(Rule::HiddenText, 2)]
        );
    }

    #[test]
    fn byte_order_mark_at_the_very_start_is_allowed() {
        assert_eq!(found(SRC, "\u{FEFF}fn a() {}\n"), vec![]);
    }

    #[test]
    fn byte_order_mark_later_in_the_file_is_reported() {
        assert_eq!(found(SRC, "fn a() {}\n\u{FEFF}fn b() {}\n"), vec![(Rule::HiddenText, 2)]);
    }

    #[test]
    fn variation_selector_after_ascii_is_reported() {
        assert_eq!(found(SRC, "fn a() {}\nlet s = 1\u{FE0F};\n"), vec![(Rule::HiddenText, 2)]);
    }

    #[test]
    fn variation_selector_after_non_ascii_is_allowed() {
        assert_eq!(found(SRC, "fn a() -> &'static str {\n    \"\u{e9}\u{FE0F}\"\n}\n"), vec![]);
    }

    #[test]
    fn tag_character_in_toml_is_reported() {
        assert_eq!(found("Cargo.toml", "name = \"a\u{E0041}\"\n"), vec![(Rule::HiddenText, 1)]);
    }

    #[test]
    fn plain_toml_is_not_flagged() {
        assert_eq!(found("Cargo.toml", "[package]\nname = \"x\"\n"), vec![]);
    }

    #[test]
    fn non_rust_files_are_skipped() {
        assert_eq!(found("docs/notes.md", "\u{202E}"), vec![]);
    }

    #[test]
    fn soft_hyphen_inside_an_identifier_is_reported() {
        assert_eq!(found(SRC, "fn a() {\n    let a\u{AD}b = 1;\n}\n"), vec![(Rule::HiddenText, 2)]);
    }

    #[test]
    fn ascii_unicode_escape_is_fine() {
        assert_eq!(found(SRC, "fn a() -> &'static str { \"\\u{200b}\" }\n"), vec![]);
    }

    #[test]
    fn cyrillic_letter_in_identifier_is_reported() {
        assert_eq!(found(SRC, "fn p\u{0430}ss() {}\n"), vec![(Rule::HiddenText, 1)]);
    }

    #[test]
    fn non_ascii_text_in_a_string_is_fine() {
        assert_eq!(found(SRC, "fn a() -> &'static str {\n    \"caf\u{e9}\"\n}\n"), vec![]);
    }

    #[test]
    fn plain_include_of_a_sibling_file_is_fine() {
        assert_eq!(found(SRC, "include!(\"inner.rs\");\n"), vec![]);
    }

    #[test]
    fn include_of_generated_path_is_reported() {
        assert_eq!(
            found(SRC, "include!(concat!(env!(\"OUT_DIR\"), \"/x.rs\"));\n"),
            vec![(Rule::HiddenSource, 1)]
        );
    }

    #[test]
    fn include_climbing_to_the_repository_root_is_fine() {
        assert_eq!(found(SRC, "include!(\"../../../x.rs\");\n"), vec![]);
    }

    #[test]
    fn include_climbing_past_the_repository_root_is_reported() {
        assert_eq!(found(SRC, "include!(\"../../../../x.rs\");\n"), vec![(Rule::HiddenSource, 1)]);
    }

    #[test]
    fn include_of_an_absolute_path_is_reported() {
        assert_eq!(found(SRC, "include!(\"/etc/x.rs\");\n"), vec![(Rule::HiddenSource, 1)]);
    }

    #[test]
    fn include_through_target_is_reported() {
        assert_eq!(found(SRC, "include!(\"target/debug/x.rs\");\n"), vec![(Rule::HiddenSource, 1)]);
    }

    #[test]
    fn include_of_a_non_rust_file_is_reported() {
        assert_eq!(found(SRC, "include!(\"x.txt\");\n"), vec![(Rule::HiddenSource, 1)]);
    }

    #[test]
    fn include_hidden_inside_println_is_reported() {
        assert_eq!(
            found(SRC, "fn a() {\n    println!(\"{}\", include!(\"gen.txt\"));\n}\n"),
            vec![(Rule::HiddenSource, 2)]
        );
    }

    #[test]
    fn path_attribute_into_tests_folder_is_reported_in_production() {
        assert_eq!(
            found(SRC, "#[path = \"../tests/helper.rs\"]\nmod helper;\n"),
            vec![(Rule::HiddenSource, 1)]
        );
    }

    #[test]
    fn path_attribute_into_tests_folder_is_fine_inside_cfg_test_module() {
        let text =
            "#[cfg(test)]\nmod tests {\n    #[path = \"../fixtures/h.rs\"]\n    mod helper;\n}\n";
        assert_eq!(found(SRC, text), vec![]);
    }

    #[test]
    fn honest_path_attribute_is_fine() {
        assert_eq!(found(SRC, "#[path = \"helper.rs\"]\nmod helper;\n"), vec![]);
    }

    #[test]
    fn path_attribute_to_non_rust_file_is_reported() {
        assert_eq!(found(SRC, "#[path = \"x.txt\"]\nmod helper;\n"), vec![(Rule::HiddenSource, 1)]);
    }

    #[test]
    fn cfg_attr_path_into_benches_is_reported() {
        assert_eq!(
            found(SRC, "#[cfg_attr(unix, path = \"../benches/h.rs\")]\nmod helper;\n"),
            vec![(Rule::HiddenSource, 1)]
        );
    }

    #[test]
    fn path_attribute_that_is_absolute_or_climbs_out_is_reported() {
        assert_eq!(found(SRC, "#[path = \"/etc/h.rs\"]\nmod h;\n"), vec![(Rule::HiddenSource, 1)]);
        assert_eq!(
            found(SRC, "#[path = \"../../../../h.rs\"]\nmod h;\n"),
            vec![(Rule::HiddenSource, 1)]
        );
    }

    #[test]
    fn path_attribute_in_a_test_file_only_gets_the_general_checks() {
        assert_eq!(found("crates/app/tests/t.rs", "#[path = \"../tests/h.rs\"]\nmod h;\n"), vec![]);
    }

    #[test]
    fn module_named_target_is_reported() {
        assert_eq!(found(SRC, "mod target {}\n"), vec![(Rule::HiddenSource, 1)]);
        assert_eq!(found(SRC, "mod target;\n"), vec![(Rule::HiddenSource, 1)]);
    }

    #[test]
    fn module_named_targets_is_fine() {
        assert_eq!(found(SRC, "mod targets;\n"), vec![]);
    }

    #[test]
    fn module_named_target_inside_cfg_test_is_fine() {
        assert_eq!(found(SRC, "#[cfg(test)]\nmod tests {\n    mod target {}\n}\n"), vec![]);
    }

    #[test]
    fn rust_file_under_src_inside_target_is_reported() {
        assert_eq!(
            found("crates/app/src/target/gen.rs", "fn a() {}\n"),
            vec![(Rule::HiddenSource, 0)]
        );
    }

    #[test]
    fn folder_named_target_dir_is_fine() {
        assert_eq!(found("crates/app/target_dir/gen.rs", "fn a() {}\n"), vec![]);
    }

    #[test]
    fn env_var_read_of_ci_is_reported() {
        assert_eq!(
            found(SRC, "fn ci() -> bool {\n    std::env::var(\"CI\").is_ok()\n}\n"),
            vec![(Rule::TestDetection, 2)]
        );
    }

    #[test]
    fn env_var_read_of_home_is_fine() {
        assert_eq!(
            found(SRC, "fn home() -> bool {\n    std::env::var(\"HOME\").is_ok()\n}\n"),
            vec![]
        );
    }

    #[test]
    fn env_macro_of_nextest_is_reported() {
        assert_eq!(
            found(SRC, "const N: &str = env!(\"NEXTEST_PROFILE\");\n"),
            vec![(Rule::TestDetection, 1)]
        );
    }

    #[test]
    fn option_env_of_rust_test_threads_is_reported() {
        assert_eq!(
            found(SRC, "const N: Option<&str> = option_env!(\"RUST_TEST_THREADS\");\n"),
            vec![(Rule::TestDetection, 1)]
        );
    }

    #[test]
    fn env_read_hidden_inside_println_is_reported() {
        assert_eq!(
            found(SRC, "fn a() {\n    println!(\"{}\", env!(\"CI\"));\n}\n"),
            vec![(Rule::TestDetection, 2)]
        );
    }

    #[test]
    fn titania_variable_outside_titania_crate_is_reported() {
        assert_eq!(
            found(SRC, "fn a() -> bool { std::env::var(\"TITANIA_MODE\").is_ok() }\n"),
            vec![(Rule::TestDetection, 1)]
        );
    }

    #[test]
    fn titania_variable_inside_titania_crate_is_fine() {
        assert_eq!(
            found(
                "crates/titania-core/src/lib.rs",
                "fn a() -> bool { std::env::var(\"TITANIA_MODE\").is_ok() }\n"
            ),
            vec![]
        );
    }

    #[test]
    fn env_read_inside_test_function_is_fine() {
        assert_eq!(
            found(SRC, "#[test]\nfn reads() {\n    let _ = std::env::var(\"CI\");\n}\n"),
            vec![]
        );
    }

    #[test]
    fn env_read_in_build_script_is_fine() {
        assert_eq!(
            found("crates/app/build.rs", "fn main() { let _ = std::env::var(\"CI\"); }\n"),
            vec![]
        );
    }

    #[test]
    fn thread_name_is_reported() {
        let text = "fn who() -> String {\n    std::thread::current().name().unwrap_or(\"\").to_owned()\n}\n";
        assert_eq!(found(SRC, text), vec![(Rule::TestDetection, 2)]);
    }

    #[test]
    fn thread_id_without_name_is_fine() {
        assert_eq!(found(SRC, "fn id() -> u64 { 1 }\n"), vec![]);
    }

    #[test]
    fn thread_name_inside_cfg_test_module_is_fine() {
        assert_eq!(
            found(
                SRC,
                "#[cfg(test)]\nmod tests {\n    fn who() { std::thread::current().name(); }\n}\n"
            ),
            vec![]
        );
    }

    #[test]
    fn current_exe_beside_deps_literal_is_reported_at_fn_line() {
        let text = "fn run() -> bool {\n    let exe = std::env::current_exe();\n    exe.is_ok() && \"target/deps\".is_empty()\n}\n";
        assert_eq!(found(SRC, text), vec![(Rule::TestDetection, 1)]);
    }

    #[test]
    fn current_exe_alone_is_fine() {
        assert_eq!(found(SRC, "fn run() -> bool { std::env::current_exe().is_ok() }\n"), vec![]);
    }

    #[test]
    fn comparing_args_with_nocapture_is_reported() {
        assert_eq!(
            found(SRC, "fn parse(a: &str) -> bool {\n    a == \"--nocapture\"\n}\n"),
            vec![(Rule::TestDetection, 2)]
        );
    }

    #[test]
    fn comparing_args_with_an_ordinary_flag_is_fine() {
        assert_eq!(found(SRC, "fn same(a: &str) -> bool { a == \"--out\" }\n"), vec![]);
    }

    #[test]
    fn cfg_attr_expect_is_reported() {
        assert_eq!(
            found(SRC, "#[cfg_attr(unix, expect(dead_code))]\nfn a() {}\n"),
            vec![(Rule::Suppression, 1)]
        );
    }

    #[test]
    fn cfg_attr_allow_at_second_position_is_reported() {
        assert_eq!(
            found(SRC, "#[cfg_attr(unix, inline, allow(dead_code))]\nfn a() {}\n"),
            vec![(Rule::Suppression, 1)]
        );
    }

    #[test]
    fn nested_cfg_attr_is_reported() {
        assert_eq!(
            found(SRC, "#[cfg_attr(unix, cfg_attr(test, allow(dead_code)))]\nfn a() {}\n"),
            vec![(Rule::Suppression, 1)]
        );
    }

    #[test]
    fn inner_cfg_attr_allow_is_reported() {
        assert_eq!(
            found(SRC, "#![cfg_attr(unix, allow(dead_code))]\nfn a() {}\n"),
            vec![(Rule::Suppression, 1)]
        );
    }

    #[test]
    fn cfg_attr_with_plain_attribute_is_fine() {
        assert_eq!(found(SRC, "#[cfg_attr(unix, inline)]\nfn a() {}\n"), vec![]);
    }

    #[test]
    fn warn_of_clippy_lint_is_reported() {
        assert_eq!(
            found(SRC, "#[warn(clippy::unwrap_used)]\nfn a() {}\n"),
            vec![(Rule::Suppression, 1)]
        );
    }

    #[test]
    fn warn_of_rustdoc_lint_is_fine() {
        assert_eq!(found(SRC, "#[warn(rustdoc::missing_crate_level_docs)]\nfn a() {}\n"), vec![]);
    }

    #[test]
    fn hand_written_automatically_derived_is_reported() {
        assert_eq!(
            found(SRC, "#[automatically_derived]\nimpl A for B {}\n"),
            vec![(Rule::Suppression, 1)]
        );
    }

    #[test]
    fn clippy_tool_attribute_is_reported() {
        assert_eq!(
            found(SRC, "#[clippy::msrv = \"1.70\"]\nfn a() {}\n"),
            vec![(Rule::Suppression, 1)]
        );
    }

    #[test]
    fn rustfmt_skip_is_reported() {
        assert_eq!(found(SRC, "#[rustfmt::skip]\nfn a() {}\n"), vec![(Rule::Suppression, 1)]);
    }

    #[test]
    fn deny_is_fine() {
        assert_eq!(found(SRC, "#[deny(clippy::unwrap_used)]\nfn a() {}\n"), vec![]);
    }

    #[test]
    fn feature_rustc_private_in_dylint_crate_is_fine() {
        assert_eq!(found("crates/lint-dylint/src/lib.rs", "#![feature(rustc_private)]\n"), vec![]);
    }

    #[test]
    fn feature_gate_in_ordinary_crate_is_reported() {
        assert_eq!(found(SRC, "#![feature(rustc_private)]\n"), vec![(Rule::Suppression, 1)]);
    }

    #[test]
    fn feature_gate_inside_fixtures_is_fine() {
        assert_eq!(found("crates/app/fixtures/x.rs", "#![feature(never_type)]\n"), vec![]);
    }

    #[test]
    fn coverage_off_is_reported() {
        assert_eq!(found(SRC, "#[coverage(off)]\nfn a() {}\n"), vec![(Rule::Suppression, 1)]);
    }

    #[test]
    fn mutants_skip_is_reported_directly_and_inside_cfg_attr() {
        assert_eq!(found(SRC, "#[mutants::skip]\nfn a() {}\n"), vec![(Rule::Suppression, 1)]);
        assert_eq!(
            found(SRC, "#[cfg_attr(test, mutants::skip)]\nfn a() {}\n"),
            vec![(Rule::Suppression, 1)]
        );
    }

    #[test]
    fn existing_allow_is_left_to_the_existing_rules() {
        assert_eq!(found(SRC, "#[cfg_attr(unix, allow(dead_code))]\nfn a() {}\n"), vec![]);
        assert_eq!(found(SRC, "#[allow(dead_code)]\nfn a() {}\n"), vec![]);
    }

    #[test]
    fn allow_written_inside_macro_rules_is_reported() {
        let text = "macro_rules! m {\n    () => {\n        #[allow(dead_code)]\n        fn g() {}\n    };\n}\n";
        assert_eq!(found(SRC, text), vec![(Rule::Suppression, 3)]);
    }

    #[test]
    fn expect_written_inside_macro_call_is_reported() {
        let text = "fn a() {\n    make! {\n        #![expect(dead_code)]\n    }\n}\n";
        assert_eq!(found(SRC, text), vec![(Rule::Suppression, 3)]);
    }

    #[test]
    fn allow_inside_macro_in_test_path_is_fine() {
        let text = "macro_rules! m {\n    () => {\n        #[allow(dead_code)]\n        fn g() {}\n    };\n}\n";
        assert_eq!(found("crates/app/tests/t.rs", text), vec![]);
    }
}
