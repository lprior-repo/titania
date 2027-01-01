use rustc_ast::{
    AssocItem, AssocItemKind, AttrKind, Attribute, Block, Expr, ExprKind, HasAttrs, Item, ItemKind,
    MacCall, Stmt, StmtKind,
    visit::{Visitor, walk_expr, walk_stmt},
};
use rustc_errors::DiagDecorator;
use rustc_lint::{EarlyContext, EarlyLintPass, LintContext, LintStore};
use rustc_session::{declare_lint, impl_lint_pass};
use rustc_span::{Span, Symbol, sym};

use crate::{panic_surface::compile_time_assert_site, test_scope::is_cfg_test_attr};

const MIN_NONTRIVIAL_LINES: usize = 10;
const MIN_NONTRIVIAL_STMTS: usize = 4;
const MIN_ASSERTIONS_PER_FN: usize = 2;

declare_lint! {
    pub TIGERSTYLE_ASSERTION_DENSITY,
    Deny,
    "TIGERSTYLE_ASSERTION_DENSITY: non-trivial core function must have at least 2 assertions"
}

declare_lint! {
    pub TIGERSTYLE_CONST_INVARIANT,
    Deny,
    "TIGERSTYLE_CONST_INVARIANT: core module declaring limit or size constants must include a compile-time `const _: () = assert!(...);` check"
}

#[derive(Default)]
struct ModuleFrame {
    nested_items: usize,
    first_limit: Option<(Span, Symbol)>,
    const_assert_count: usize,
}

#[derive(Default)]
struct TigerStyleSurface {
    attribute_depth: usize,
    test_depth: usize,
    module_stack: Vec<ModuleFrame>,
}

#[derive(Default)]
struct AssertionCounter {
    count: usize,
    guards: std::collections::BTreeSet<String>,
}

impl<'ast> Visitor<'ast> for AssertionCounter {
    fn visit_mac_call(&mut self, mac: &'ast MacCall) {
        self.count = self.count.saturating_add(mac_final_name(mac).map_or(0, assertion_credit));
    }

    fn visit_item(&mut self, _item: &'ast Item) {}

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        visit_production_statement(self, stmt);
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        visit_immediate_expression(self, expr);
    }
}

fn visit_production_statement(counter: &mut AssertionCounter, stmt: &Stmt) {
    if !stmt.attrs().iter().any(|attr| attr.has_name(sym::cfg) || is_cfg_test_attr(attr)) {
        walk_stmt(counter, stmt);
    }
}

fn visit_immediate_expression(counter: &mut AssertionCounter, expr: &Expr) {
    if matches!(expr.kind, ExprKind::Closure(_) | ExprKind::Gen(..) | ExprKind::ConstBlock(_)) {
        return;
    }
    if let ExprKind::If(condition, block, _) = &expr.kind
        && is_error_guard(block)
        && independent_guard(counter, condition)
    {
        counter.count = counter.count.saturating_add(1);
    }
    walk_expr(counter, expr);
}

fn independent_guard(counter: &mut AssertionCounter, condition: &Expr) -> bool {
    let Some(test) = std::iter::successors(Some(condition), |value| match &value.kind {
        ExprKind::Paren(inner) => Some(inner.as_ref()),
        _ => None,
    })
    .last() else {
        return false;
    };
    if matches!(test.kind, ExprKind::Lit(_)) {
        return false;
    }
    if let ExprKind::Binary(_, left, right) = &test.kind
        && rustc_ast_pretty::pprust::expr_to_string(left)
            == rustc_ast_pretty::pprust::expr_to_string(right)
    {
        return false;
    }
    counter.guards.insert(rustc_ast_pretty::pprust::expr_to_string(test))
}

fn is_error_guard(block: &Block) -> bool {
    let [statement] = block.stmts.as_slice() else { return false };
    if statement.attrs().iter().any(|attr| attr.has_name(sym::cfg)) {
        return false;
    }
    let (StmtKind::Semi(expr) | StmtKind::Expr(expr)) = &statement.kind else { return false };
    let ExprKind::Ret(Some(value)) = &expr.kind else { return false };
    let ExprKind::Call(constructor, _) = &value.kind else { return false };
    matches!(&constructor.kind, ExprKind::Path(None, path)
        if path.segments.last().is_some_and(|part| part.ident.as_str() == "Err"))
}

impl_lint_pass!(TigerStyleSurface => [
    TIGERSTYLE_ASSERTION_DENSITY,
    TIGERSTYLE_CONST_INVARIANT,
]);

pub(crate) fn register(lint_store: &mut LintStore) {
    lint_store.register_lints(&[TIGERSTYLE_ASSERTION_DENSITY, TIGERSTYLE_CONST_INVARIANT]);
    lint_store.register_pre_expansion_pass(|| -> Box<dyn EarlyLintPass> {
        Box::new(TigerStyleSurface::default())
    });
}

impl EarlyLintPass for TigerStyleSurface {
    fn check_attributes(&mut self, _cx: &EarlyContext<'_>, attrs: &[Attribute]) {
        enter_attributes(self, attrs);
    }

    fn check_attributes_post(&mut self, cx: &EarlyContext<'_>, attrs: &[Attribute]) {
        exit_attributes(self, cx, attrs);
    }

    fn check_item(&mut self, cx: &EarlyContext<'_>, item: &Item) {
        enter_item(self, cx, item);
    }

    fn check_item_post(&mut self, cx: &EarlyContext<'_>, item: &Item) {
        exit_item(self, cx, item);
    }

    fn check_impl_item(&mut self, cx: &EarlyContext<'_>, item: &AssocItem) {
        check_assoc_item(self, cx, item);
    }

    fn check_trait_item(&mut self, cx: &EarlyContext<'_>, item: &AssocItem) {
        check_assoc_item(self, cx, item);
    }
}

fn test_scope(attrs: &[Attribute]) -> usize {
    usize::from(attrs.iter().any(|attr| is_cfg_test_attr(attr) || is_test_fn_attr(attr)))
}

fn enter_attributes(state: &mut TigerStyleSurface, attrs: &[Attribute]) {
    if state.attribute_depth == 0 {
        state.module_stack.push(ModuleFrame::default());
    }
    state.attribute_depth = state.attribute_depth.saturating_add(1);
    state.test_depth = state.test_depth.saturating_add(test_scope(attrs));
}

fn exit_attributes(state: &mut TigerStyleSurface, cx: &EarlyContext<'_>, attrs: &[Attribute]) {
    state.test_depth = state.test_depth.saturating_sub(test_scope(attrs));
    state.attribute_depth = state.attribute_depth.saturating_sub(1);
    if state.attribute_depth == 0 {
        finish_module(state, cx);
    }
}

fn exit_item(state: &mut TigerStyleSurface, cx: &EarlyContext<'_>, item: &Item) {
    if state.test_depth != 0 {
        return;
    }
    if matches!(item.kind, ItemKind::Mod(..)) {
        finish_module(state, cx);
    } else if let Some(frame) = state.module_stack.last_mut() {
        frame.nested_items = frame.nested_items.saturating_sub(1);
    }
}

fn enter_item(state: &mut TigerStyleSurface, cx: &EarlyContext<'_>, item: &Item) {
    if state.test_depth != 0 {
        return;
    }
    if matches!(item.kind, ItemKind::Mod(..)) {
        state.module_stack.push(ModuleFrame::default());
        return;
    }
    let Some(frame) = state.module_stack.last_mut() else {
        return;
    };
    frame.nested_items = frame.nested_items.saturating_add(1);
    if let ItemKind::Fn(func) = &item.kind {
        check_fn_body(cx, item.span, func.body.as_deref());
    } else if frame.nested_items == 1 {
        check_module_item(frame, cx, item);
    }
}

fn check_assoc_item(state: &TigerStyleSurface, cx: &EarlyContext<'_>, assoc: &AssocItem) {
    if state.test_depth == 0
        && let AssocItemKind::Fn(func) = &assoc.kind
    {
        check_fn_body(cx, assoc.span, func.body.as_deref());
    }
}

fn check_fn_body(cx: &EarlyContext<'_>, span: Span, body: Option<&Block>) {
    let Some(block) = body else {
        return;
    };
    if span.from_expansion()
        || !is_nontrivial_fn(span_line_count(cx, span), block.stmts.len())
        || !is_core_span(cx, span)
    {
        return;
    }
    let mut counter = AssertionCounter::default();
    counter.visit_block(block);
    if counter.count < MIN_ASSERTIONS_PER_FN {
        emit_assertion_density(cx, span, counter.count);
    }
}

fn check_module_item(frame: &mut ModuleFrame, cx: &EarlyContext<'_>, item: &Item) {
    let name = match &item.kind {
        ItemKind::Const(value) if value.ident.as_str() != "_" => value.ident.name,
        ItemKind::Const(_) if compile_time_assert_site(item).is_some() => {
            frame.const_assert_count = frame.const_assert_count.saturating_add(1);
            return;
        }
        ItemKind::MacCall(mac) if mac_final_name(mac) == Some("const_assert_size") => {
            frame.const_assert_count = frame.const_assert_count.saturating_add(1);
            return;
        }
        _ => return,
    };
    if frame.first_limit.is_none()
        && !item.span.from_expansion()
        && is_limit_const_name(name.as_str())
        && is_core_span(cx, item.span)
    {
        frame.first_limit = Some((item.span, name));
    }
}

fn finish_module(state: &mut TigerStyleSurface, cx: &EarlyContext<'_>) {
    let Some(frame) = state.module_stack.pop() else {
        return;
    };
    if needs_const_invariant(frame.first_limit.is_some(), frame.const_assert_count)
        && let Some((span, name)) = frame.first_limit
    {
        emit_const_invariant(cx, span, name.as_str());
    }
}

fn emit_assertion_density(cx: &EarlyContext<'_>, span: Span, found: usize) {
    cx.emit_span_lint(
        TIGERSTYLE_ASSERTION_DENSITY,
        span,
        DiagDecorator(|diag| {
            let _decorated = diag
                .primary_message(format!(
                    "TIGERSTYLE_ASSERTION_DENSITY: non-trivial core function has {found}/{MIN_ASSERTIONS_PER_FN} assertions"
                ))
                .help("use independent release-active checks, such as `if invalid { return Err(...); }` for typed validation");
        }),
    );
}

fn emit_const_invariant(cx: &EarlyContext<'_>, span: Span, name: &str) {
    cx.emit_span_lint(
        TIGERSTYLE_CONST_INVARIANT,
        span,
        DiagDecorator(|diag| {
            let _decorated = diag
                .primary_message(format!(
                    "TIGERSTYLE_CONST_INVARIANT: core module defines `{name}` without a compile-time `const _: () = assert!(...);` check"
                ))
                .help("add a `const _: () = assert!(...);` verifying constant bounds or type-size relationships");
        }),
    );
}

pub(crate) fn is_core_span(cx: &impl LintContext, span: Span) -> bool {
    let source_map = cx.sess().source_map();
    let Some(path) = source_map.span_to_filename(span).into_local_path() else {
        return false;
    };
    is_core_source_path(&path.to_string_lossy())
        || path.starts_with("src")
            && source_map
                .working_dir()
                .local_path()
                .and_then(std::path::Path::file_name)
                .and_then(std::ffi::OsStr::to_str)
                .is_some_and(|name| {
                    name == "core" || name.ends_with("-core") || name.ends_with("-flow")
                })
}

fn span_line_count(cx: &EarlyContext<'_>, span: Span) -> usize {
    let source_map = cx.sess().source_map();
    let Ok(start) = source_map.lookup_line(span.lo()) else {
        return 0;
    };
    let Ok(end) = source_map.lookup_line(span.hi()) else {
        return 0;
    };
    end.line.saturating_sub(start.line).saturating_add(1)
}

pub(crate) fn mac_final_name(mac: &MacCall) -> Option<&str> {
    mac.path.segments.last().map(|segment| segment.ident.as_str())
}

fn is_test_fn_attr(attr: &Attribute) -> bool {
    if attr.has_name(sym::test) {
        return true;
    }
    let AttrKind::Normal(normal) = &attr.kind else {
        return false;
    };
    normal.item.path.segments.last().is_some_and(|seg| seg.ident.as_str() == "test")
}

pub(crate) fn is_core_source_path(path: &str) -> bool {
    let converted;
    let normalized = if path.contains('\\') {
        converted = path.replace('\\', "/");
        converted.as_str()
    } else {
        path
    };
    let markers = ["/crates/core/src/", "/src/core/", "/src/domain/", "-core/src/", "-flow/src/"];
    markers.iter().any(|marker| normalized.contains(marker))
        || normalized.starts_with("crates/core/src/")
        || normalized.starts_with("src/core/")
        || normalized.starts_with("src/domain/")
        || std::path::Path::new(normalized).ends_with("src/core.rs")
        || std::path::Path::new(normalized).ends_with("src/domain.rs")
}

pub(crate) fn is_limit_const_name(name: &str) -> bool {
    let prefixes = ["MAX_", "MIN_", "ATT3_MAX_"];
    let suffixes = ["_MAX", "_MIN", "_LIMIT", "_CAP", "_BYTES", "_SIZE", "_LEN", "_COUNT"];
    prefixes.iter().any(|prefix| name.starts_with(prefix))
        || suffixes.iter().any(|suffix| name.ends_with(suffix))
}

pub(crate) fn assertion_credit(macro_name: &str) -> usize {
    match macro_name {
        "assert" | "assert_eq" | "assert_ne" => 1,
        _ => 0,
    }
}

pub(crate) const fn is_nontrivial_fn(line_count: usize, stmt_count: usize) -> bool {
    line_count >= MIN_NONTRIVIAL_LINES && stmt_count >= MIN_NONTRIVIAL_STMTS
}

pub(crate) const fn needs_const_invariant(
    has_limit_const: bool,
    const_assert_count: usize,
) -> bool {
    has_limit_const && const_assert_count == 0
}

#[cfg(test)]
mod tests {
    use super::{
        assertion_credit, is_core_source_path, is_limit_const_name, is_nontrivial_fn,
        needs_const_invariant,
    };

    const fn check(condition: bool, message: &'static str) -> Result<(), &'static str> {
        if condition { Ok(()) } else { Err(message) }
    }

    #[test]
    fn core_source_path_matches_core_and_flow_crates() -> Result<(), &'static str> {
        check(is_core_source_path("crates/scarlett-flow/src/engine/tokens.rs"), "flow crate")?;
        check(is_core_source_path("crates/scarlett-core/src/lease.rs"), "core crate")?;
        check(is_core_source_path("crates/core/src/lib.rs"), "workspace core")?;
        check(is_core_source_path(r"C:\app\crates\core\src\lib.rs"), "Windows core")?;
        check(!is_core_source_path("crates/core/tests/limits.rs"), "core tests")?;
        check(is_core_source_path("src/core/state.rs"), "src/core")?;
        check(is_core_source_path("src/domain/order.rs"), "src/domain")?;
        check(!is_core_source_path("crates/scarlett-runtime/src/flow/store/turn.rs"), "runtime")?;
        check(!is_core_source_path("crates/scarlett-server/src/main.rs"), "server")
    }

    #[test]
    fn flat_module_files_match_directory_modules() -> Result<(), &'static str> {
        check(is_core_source_path("src/core.rs"), "flat core")?;
        check(is_core_source_path("pkg/src/domain.rs"), "flat domain")?;
        check(is_core_source_path(r"C:\pkg\src\domain.rs"), "Windows flat domain")?;
        check(!is_core_source_path("pkg/not_src/core.rs"), "distinct directory")?;
        check(!is_core_source_path("pkg/src/core.rs.old"), "extension")
    }

    #[test]
    fn limit_const_name_matches_bounds_and_sizes() -> Result<(), &'static str> {
        check(is_limit_const_name("MAX_GRAPH_NODES"), "MAX_GRAPH_NODES")?;
        check(is_limit_const_name("ATT3_MAX_PAYLOAD_BYTES"), "ATT3_MAX_PAYLOAD_BYTES")?;
        check(is_limit_const_name("HEADER_SIZE"), "HEADER_SIZE")?;
        check(is_limit_const_name("QUEUE_CAP"), "QUEUE_CAP")?;
        check(!is_limit_const_name("DEFAULT_LABEL"), "DEFAULT_LABEL")?;
        check(!is_limit_const_name("VERSION"), "VERSION")
    }

    #[test]
    fn assertion_credit_rejects_debug_and_unverified_macro_names() -> Result<(), &'static str> {
        check(assertion_credit("assert") == 1, "assert")?;
        check(assertion_credit("debug_assert") == 0, "debug_assert")?;
        check(assertion_credit("assert_eq") == 1, "assert_eq")?;
        check(assertion_credit("assert_pair") == 0, "assert_pair")?;
        check(assertion_credit("const_assert_size") == 0, "const_assert_size")?;
        check(assertion_credit("println") == 0, "println")
    }

    #[test]
    fn nontrivial_and_const_invariant_predicates_enforce_thresholds() -> Result<(), &'static str> {
        check(!is_nontrivial_fn(9, 4), "below line threshold")?;
        check(!is_nontrivial_fn(10, 3), "below stmt threshold")?;
        check(is_nontrivial_fn(10, 4), "at threshold")?;
        check(needs_const_invariant(true, 0), "missing const assert")?;
        check(!needs_const_invariant(true, 1), "has const assert")?;
        check(!needs_const_invariant(false, 0), "no limit const")
    }
}
