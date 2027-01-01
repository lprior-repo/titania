use crate::{
    Change,
    source::{self, line_of, tokens},
};
use proc_macro2::{Span, TokenTree};
use quote::ToTokens;
use std::collections::BTreeMap;
use syn::{
    Block, Expr, Ident, Macro, Signature,
    ext::IdentExt as _,
    spanned::Spanned as _,
    visit::{self, Visit},
};

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Site {
    scope: String,
    rule: &'static str,
    expression: String,
}

type Sites = Vec<(Site, u32)>;
pub type Findings = Vec<(u32, &'static str)>;
struct Pass {
    scope: Vec<String>,
    core: bool,
    sites: Sites,
}

pub fn check(change: &Change<'_>) -> Result<Findings, String> {
    let mut known = BTreeMap::<Site, usize>::new();
    for (site, _) in scan(change.path, change.before)? {
        let count = known.entry(site).or_default();
        *count = count.saturating_add(1);
    }
    Ok(scan(change.path, change.after)?
        .into_iter()
        .filter(|(site, _)| !consume(&mut known, site))
        .map(|(site, line)| (line, site.rule))
        .collect())
}

fn consume(known: &mut BTreeMap<Site, usize>, site: &Site) -> bool {
    let Some(count) = known.get_mut(site).filter(|value| **value > 0) else { return false };
    *count = count.saturating_sub(1);
    true
}

fn scan(path: &str, input: Option<&str>) -> Result<Sites, String> {
    let Some(text) = input else { return Ok(Vec::new()) };
    let file = syn::parse_file(text)
        .map_err(|error| format!("{path}:{}: {error}", line_of(error.span())))?;
    let normalized = format!("/{}", path.replace('\\', "/"));
    let core = ["/crates/core/src/", "/src/core/", "/src/domain/", "-core/src/", "-flow/src/"]
        .iter()
        .any(|dir| normalized.contains(dir))
        || normalized.ends_with("/src/core.rs")
        || normalized.ends_with("/src/domain.rs");
    let mut pass = Pass { scope: Vec::new(), core, sites: Vec::new() };
    pass.visit_file(&file);
    Ok(pass.sites)
}

impl Pass {
    fn record(&mut self, rule: &'static str, span: Span, node: &impl ToTokens) {
        let site = Site { scope: self.scope.join("::"), rule, expression: tokens(node) };
        self.sites.push((site, line_of(span)));
    }
}

fn within(pass: &mut Pass, name: String, body: impl FnOnce(&mut Pass)) {
    pass.scope.push(name);
    body(pass);
    drop(pass.scope.pop());
}

fn function(pass: &mut Pass, sig: &Signature, block: Option<&Block>, body: impl FnOnce(&mut Pass)) {
    within(pass, sig.ident.to_string(), |state| {
        length(state, sig, block);
        body(state);
    });
}

fn length(pass: &mut Pass, sig: &Signature, block: Option<&Block>) {
    let Some(block) = block else { return };
    let lines = block
        .brace_token
        .span
        .close()
        .end()
        .line
        .saturating_sub(sig.span().start().line)
        .saturating_add(1);
    if lines > 70 {
        pass.record("FN_LINE_LIMIT", sig.span(), &lines);
    }
}

fn call(pass: &mut Pass, name: &Ident, node: &impl ToTokens) {
    if let Some(rule) = call_rule(&name.unraw().to_string(), pass.core) {
        pass.record(rule, name.span(), node);
    }
}

fn macro_name(pass: &mut Pass, name: &Ident, mac: &Macro) {
    if let Some(rule) = macro_rule(&name.unraw().to_string(), pass.core) {
        pass.record(rule, name.span(), mac);
    }
}

fn call_rule(name: &str, core: bool) -> Option<&'static str> {
    match name {
        "unwrap" | "unwrap_err" | "unwrap_unchecked" | "unwrap_err_unchecked" => {
            Some("FUNC_UNWRAP_USED")
        }
        "expect" | "expect_err" => Some("FUNC_EXPECT_USED"),
        "unwrap_or" | "unwrap_or_default" | "unwrap_or_else" => Some("FUNC_UNWRAP_OR"),
        "ok" => Some("FUNC_RESULT_OK"),
        "clone" | "clone_from" | "clone_into" | "cloned" | "clone_from_slice" | "to_owned"
        | "to_vec" | "to_vec_in" | "extend_from_slice" | "extend_from_within" => {
            Some("OWNERSHIP_EXPLICIT_CLONE")
        }
        "forget" | "forget_unsized" | "leak" => Some("OWNERSHIP_RESOURCE_LEAK"),
        "unbounded_channel" | "unbounded" => Some("TIGERSTYLE_UNBOUNDED_CHANNEL"),
        "default" if core => Some("TIGERSTYLE_DEFAULTS"),
        "now" | "random" | "thread_rng" | "getrandom" if core => Some("TIGERSTYLE_NONDETERMINISM"),
        "with_capacity" | "reserve" | "reserve_exact" | "push_str" | "try_reserve"
        | "try_reserve_exact" | "to_string"
            if core =>
        {
            Some("TIGERSTYLE_RUNTIME_ALLOCATION")
        }
        _ => None,
    }
}

fn macro_rule(name: &str, core: bool) -> Option<&'static str> {
    match name {
        "panic" => Some("HOLZMAN_PANIC_PANIC"),
        "unreachable" => Some("HOLZMAN_PANIC_UNREACHABLE"),
        "unimplemented" => Some("HOLZMAN_PANIC_UNIMPLEMENTED"),
        "todo" => Some("HOLZMAN_PANIC_TODO"),
        "dbg" => Some("HOLZMAN_PANIC_DBG"),
        "debug_assert" | "debug_assert_eq" | "debug_assert_ne" => Some("TIGERSTYLE_DEBUG_ASSERT"),
        "vec" | "format" if core => Some("TIGERSTYLE_RUNTIME_ALLOCATION"),
        _ => None,
    }
}

fn nested(pass: &mut Pass, mac: &Macro, pair: &[TokenTree]) {
    match pair {
        [TokenTree::Punct(punct), TokenTree::Ident(name)]
            if matches!(punct.as_char(), '.' | ':') =>
        {
            call(pass, name, mac);
        }
        [TokenTree::Ident(name), TokenTree::Punct(punct)] if punct.as_char() == '!' => {
            macro_name(pass, name, mac);
        }
        _ => {}
    }
}

fn peel(expr: &Expr) -> &Expr {
    std::iter::successors(Some(expr), |node| match node {
        Expr::Paren(paren) => Some(paren.expr.as_ref()),
        Expr::Group(group) => Some(group.expr.as_ref()),
        _ => None,
    })
    .last()
    .map_or(expr, |node| node)
}

fn expression_rule(expr: &Expr) -> Option<&'static str> {
    match expr {
        Expr::Unsafe(_) => Some("BYPASS_INTERNAL_UNSAFE"),
        Expr::Cast(_) => Some("clippy::as_conversions"),
        Expr::Index(_) => Some("clippy::indexing_slicing"),
        Expr::Loop(_) => Some("BOUNDED_EXECUTION_UNBOUNDED_LOOP"),
        Expr::While(item) if !matches!(peel(&item.cond), Expr::Let(_)) => {
            Some("BOUNDED_EXECUTION_UNBOUNDED_LOOP")
        }
        Expr::ForLoop(item) if matches!(peel(&item.expr), Expr::Range(range) if range.end.is_none()) => {
            Some("TIGERSTYLE_UNBOUNDED_ITERATION")
        }
        _ => None,
    }
}

fn scan_item_mod(state: &mut Pass, node: &syn::ItemMod) {
    if source::is_test_module(&node.attrs) {
        return;
    }
    within(state, node.ident.to_string(), |pass| visit::visit_item_mod(pass, node));
}

fn scan_item_impl(state: &mut Pass, node: &syn::ItemImpl) {
    let name = node.trait_.as_ref().map_or_else(String::new, |(_, path, _)| tokens(path));
    within(state, format!("{name} for {}", tokens(&node.self_ty)), |pass| {
        visit::visit_item_impl(pass, node);
    });
}

fn scan_item_trait(state: &mut Pass, node: &syn::ItemTrait) {
    within(state, node.ident.to_string(), |pass| visit::visit_item_trait(pass, node));
}

fn scan_item_fn(state: &mut Pass, node: &syn::ItemFn) {
    if node.attrs.iter().any(|attr| attr.path().is_ident("test"))
        || source::is_test_module(&node.attrs)
    {
        return;
    }
    function(state, &node.sig, Some(&node.block), |pass| visit::visit_item_fn(pass, node));
}

fn scan_impl_item_fn(state: &mut Pass, node: &syn::ImplItemFn) {
    function(state, &node.sig, Some(&node.block), |pass| visit::visit_impl_item_fn(pass, node));
}

fn scan_trait_item_fn(state: &mut Pass, node: &syn::TraitItemFn) {
    function(state, &node.sig, node.default.as_ref(), |pass| {
        visit::visit_trait_item_fn(pass, node);
    });
}

fn scan_expr(state: &mut Pass, node: &Expr) {
    if let Some(rule) = expression_rule(node) {
        state.record(rule, node.span(), node);
    }
    visit::visit_expr(state, node);
}

fn repeated_name(state: &Pass, ident: &Ident) -> bool {
    state.core && state.scope.last().is_some_and(|name| ident == name.as_str())
}

fn recursive_call(state: &Pass, node: &syn::ExprCall) -> bool {
    let Expr::Path(target) = peel(&node.func) else { return false };
    let path = &target.path;
    let Some(last) = path.segments.last() else { return false };
    repeated_name(state, &last.ident)
        && (path.segments.len() == 1
            || (path.segments.len() == 2
                && path
                    .segments
                    .first()
                    .is_some_and(|segment| segment.ident == "Self" || segment.ident == "self")))
}

fn scan_expr_method_call(state: &mut Pass, node: &syn::ExprMethodCall) {
    if repeated_name(state, &node.method)
        && matches!(peel(&node.receiver),Expr::Path(path) if path.path.is_ident("self"))
    {
        state.record("TIGERSTYLE_RECURSION", node.method.span(), node);
    }
    call(state, &node.method, node);
    visit::visit_expr_method_call(state, node);
}

fn qualified(state: &mut Pass, path: &syn::Path, expression: &impl ToTokens, has_arguments: bool) {
    let Some(last) = path.segments.last().filter(|_| path.segments.len() > 1) else { return };
    call(state, &last.ident, expression);
    if !has_arguments && last.ident == "channel" && path.segments.iter().any(|s| s.ident == "mpsc")
    {
        state.record("TIGERSTYLE_UNBOUNDED_CHANNEL", last.ident.span(), expression);
    }
    if state.core && allocates(path, &last.ident) {
        state.record("TIGERSTYLE_RUNTIME_ALLOCATION", last.ident.span(), expression);
    }
}

fn allocates(path: &syn::Path, name: &Ident) -> bool {
    let Some(owner) = path.segments.iter().rev().nth(1) else { return false };
    match name.to_string().as_str() {
        "new" | "pin" => matches!(owner.ident.to_string().as_str(), "Box" | "Rc" | "Arc"),
        "from" | "from_iter" => {
            matches!(owner.ident.to_string().as_str(), "Vec" | "String" | "Box" | "Arc" | "Rc")
        }
        _ => false,
    }
}

fn scan_expr_call(state: &mut Pass, node: &syn::ExprCall) {
    if recursive_call(state, node) {
        state.record("TIGERSTYLE_RECURSION", node.func.span(), node);
    }
    let Expr::Path(path) = node.func.as_ref() else { return visit::visit_expr_call(state, node) };
    qualified(state, &path.path, node, !node.args.is_empty());
    for attr in &node.attrs {
        state.visit_attribute(attr);
    }
    visit::visit_expr_path(state, path);
    for arg in &node.args {
        state.visit_expr(arg);
    }
}

fn scan_field(state: &mut Pass, node: &syn::Field) {
    if state.core
        && let syn::Type::Path(path) = &node.ty
        && path.path.segments.last().is_some_and(|s| s.ident == "usize" || s.ident == "isize")
    {
        state.record("TIGERSTYLE_NATIVE_WIDTH_FIELD", node.span(), node);
    }
    visit::visit_field(state, node);
}

#[derive(Default)]
struct Condition {
    compound: bool,
}

impl<'ast> Visit<'ast> for Condition {
    fn visit_expr_binary(&mut self, expr: &'ast syn::ExprBinary) {
        self.compound |= matches!(expr.op, syn::BinOp::And(_) | syn::BinOp::Or(_));
        visit::visit_expr_binary(self, expr);
    }
}

fn first_condition(input: syn::parse::ParseStream<'_>) -> syn::Result<Expr> {
    let condition = input.parse::<Expr>()?;
    let _diagnostic = input.parse::<proc_macro2::TokenStream>()?;
    Ok(condition)
}

fn compound_assertion(node: &Macro) -> bool {
    if node.path.segments.last().is_none_or(|segment| segment.ident.unraw() != "assert") {
        return false;
    }
    let Ok(condition) = node.parse_body_with(first_condition) else { return false };
    let mut visitor = Condition::default();
    visitor.visit_expr(&condition);
    visitor.compound
}

fn scan_macro(state: &mut Pass, node: &Macro) {
    if state.core && compound_assertion(node) {
        state.record("TIGERSTYLE_COMPOUND_ASSERT", node.span(), node);
    }
    if let Some(last) = node.path.segments.last() {
        macro_name(state, &last.ident, node);
    }
    for level in crate::token_walk::walk(vec![node.tokens.to_token_stream()]) {
        scan_pairs(state, node, &level.trees);
    }
}

fn scan_pairs(state: &mut Pass, node: &Macro, trees: &[TokenTree]) {
    for pair in trees.windows(2) {
        nested(state, node, pair);
    }
}

fn scan_attribute(state: &mut Pass, node: &syn::Attribute) {
    if node.path().is_ident("allow") || node.path().is_ident("expect") {
        state.record("INTEGRITY_SUPPRESSION", node.span(), node);
    }
    visit::visit_attribute(state, node);
}

impl<'ast> Visit<'ast> for Pass {
    fn visit_item_mod(&mut self, node: &'ast syn::ItemMod) {
        scan_item_mod(self, node);
    }
    fn visit_item_impl(&mut self, node: &'ast syn::ItemImpl) {
        scan_item_impl(self, node);
    }
    fn visit_item_trait(&mut self, node: &'ast syn::ItemTrait) {
        scan_item_trait(self, node);
    }
    fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
        scan_item_fn(self, node);
    }
    fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
        scan_impl_item_fn(self, node);
    }
    fn visit_trait_item_fn(&mut self, node: &'ast syn::TraitItemFn) {
        scan_trait_item_fn(self, node);
    }
    fn visit_expr(&mut self, node: &'ast Expr) {
        scan_expr(self, node);
    }
    fn visit_expr_method_call(&mut self, node: &'ast syn::ExprMethodCall) {
        scan_expr_method_call(self, node);
    }
    fn visit_expr_path(&mut self, node: &'ast syn::ExprPath) {
        qualified(self, &node.path, node, false);
        visit::visit_expr_path(self, node);
    }
    fn visit_expr_call(&mut self, node: &'ast syn::ExprCall) {
        scan_expr_call(self, node);
    }
    fn visit_field(&mut self, node: &'ast syn::Field) {
        scan_field(self, node);
    }
    fn visit_macro(&mut self, node: &'ast Macro) {
        scan_macro(self, node);
    }
    fn visit_attribute(&mut self, node: &'ast syn::Attribute) {
        scan_attribute(self, node);
    }
}
