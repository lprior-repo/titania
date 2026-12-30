use rustc_ast::{
    AssocItem, AssocItemKind, AttrKind, Attribute, Block, ConstItem, ConstItemRhsKind, Item,
    ItemKind, MacCall,
    visit::{Visitor, walk_mac},
};
use rustc_errors::DiagDecorator;
use rustc_lint::{EarlyContext, EarlyLintPass, LintContext, LintStore};
use rustc_session::{declare_lint, impl_lint_pass};
use rustc_span::{Span, sym};

use crate::test_scope::is_cfg_test_module;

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
    first_limit_span: Option<Span>,
    first_limit_name: Option<String>,
    const_assert_count: usize,
}

#[derive(Default)]
struct TigerStyleSurface {
    attribute_depth: usize,
    test_module_depth: usize,
    module_stack: Vec<ModuleFrame>,
}

#[derive(Default)]
struct AssertionCounter {
    count: usize,
}

impl<'ast> Visitor<'ast> for AssertionCounter {
    fn visit_mac_call(&mut self, mac: &'ast MacCall) {
        count_mac_call(self, mac);
    }

    fn visit_item(&mut self, item: &'ast Item) {
        self.count = self.count.saturating_add(local_const_credit(item));
    }
}

fn local_const_credit(item: &Item) -> usize {
    match &item.kind {
        ItemKind::Const(value) if value.ident.as_str() == "_" => {
            count_const_assertions(&value.rhs_kind)
        }
        _ => 0,
    }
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

    fn check_attributes_post(&mut self, cx: &EarlyContext<'_>, _attrs: &[Attribute]) {
        exit_attributes(self, cx);
    }

    fn check_item(&mut self, cx: &EarlyContext<'_>, item: &Item) {
        enter_item(self, cx, item);
    }

    fn check_item_post(&mut self, cx: &EarlyContext<'_>, item: &Item) {
        exit_item(self, cx, item);
    }
}

fn enter_attributes(state: &mut TigerStyleSurface, attrs: &[Attribute]) {
    if state.attribute_depth == 0 {
        state.test_module_depth =
            usize::from(attrs.iter().any(crate::test_scope::is_cfg_test_attr));
        state.module_stack.push(ModuleFrame::default());
    }
    state.attribute_depth = state.attribute_depth.saturating_add(1);
}

fn exit_attributes(state: &mut TigerStyleSurface, cx: &EarlyContext<'_>) {
    state.attribute_depth = state.attribute_depth.saturating_sub(1);
    if state.attribute_depth == 0 {
        pop_and_finish_module(state, cx);
    }
}

fn count_mac_call(counter: &mut AssertionCounter, mac: &MacCall) {
    if let Some(name) = mac_final_name(mac) {
        counter.count = counter.count.saturating_add(assertion_credit(name));
    }
    walk_mac(counter, mac);
}

fn enter_item(state: &mut TigerStyleSurface, cx: &EarlyContext<'_>, item: &Item) {
    let entering_test = is_cfg_test_module(item);
    state.test_module_depth = state.test_module_depth.saturating_add(usize::from(entering_test));
    if state.test_module_depth > 0 {
        return;
    }
    handle_item_enter(state, cx, item);
}

fn exit_item(state: &mut TigerStyleSurface, cx: &EarlyContext<'_>, item: &Item) {
    let leaving_test = is_cfg_test_module(item);
    if state.test_module_depth == 0 && matches!(item.kind, ItemKind::Mod(..)) {
        pop_and_finish_module(state, cx);
    }
    state.test_module_depth = state.test_module_depth.saturating_sub(usize::from(leaving_test));
}

fn pop_and_finish_module(state: &mut TigerStyleSurface, cx: &EarlyContext<'_>) {
    if let Some(frame) = state.module_stack.pop() {
        finish_module_frame(cx, &frame);
    }
}

fn handle_item_enter(state: &mut TigerStyleSurface, cx: &EarlyContext<'_>, item: &Item) {
    match &item.kind {
        ItemKind::Mod(..) => state.module_stack.push(ModuleFrame::default()),
        ItemKind::Fn(func) => check_fn_body(cx, item.span, &item.attrs, func.body.as_deref()),
        ItemKind::Impl(impl_block) => check_assoc_items(cx, &impl_block.items),
        ItemKind::Trait(trait_block) => check_assoc_items(cx, &trait_block.items),
        ItemKind::Const(const_item) => handle_const_item(state, cx, item.span, const_item),
        ItemKind::MacCall(mac) => handle_item_macro(state, mac),
        _ => {}
    }
}

fn check_assoc_items(cx: &EarlyContext<'_>, items: &[Box<AssocItem>]) {
    for assoc in items {
        check_assoc_item(cx, assoc);
    }
}

fn check_assoc_item(cx: &EarlyContext<'_>, assoc: &AssocItem) {
    if let AssocItemKind::Fn(func) = &assoc.kind {
        check_fn_body(cx, assoc.span, &assoc.attrs, func.body.as_deref());
    }
}

fn check_fn_body(cx: &EarlyContext<'_>, span: Span, attrs: &[Attribute], body: Option<&Block>) {
    if span.from_expansion() || !is_core_span(cx, span) || attrs.iter().any(is_test_fn_attr) {
        return;
    }
    let Some(block) = body else {
        return;
    };
    let stmt_count = block.stmts.len();
    let line_count = span_line_count(cx, span);
    if !is_nontrivial_fn(line_count, stmt_count) {
        return;
    }
    let mut counter = AssertionCounter::default();
    counter.visit_block(block);
    if counter.count < MIN_ASSERTIONS_PER_FN {
        emit_assertion_density(cx, span, counter.count);
    }
}

fn handle_const_item(
    state: &mut TigerStyleSurface,
    cx: &EarlyContext<'_>,
    span: Span,
    const_item: &ConstItem,
) {
    let name = const_item.ident.as_str();
    if name == "_" {
        let count = count_const_assertions(&const_item.rhs_kind);
        credit_module_const_assert(state, count);
        return;
    }
    record_limit_const(state, cx, span, name);
}

fn handle_item_macro(state: &mut TigerStyleSurface, mac: &MacCall) {
    if mac_final_name(mac) == Some("const_assert_size") {
        credit_module_const_assert(state, 1);
    }
}

fn count_const_assertions(rhs_kind: &ConstItemRhsKind) -> usize {
    let mut counter = AssertionCounter::default();
    if let Some(expr) = rhs_kind.expr() {
        counter.visit_expr(expr);
    }
    counter.count
}

fn credit_module_const_assert(state: &mut TigerStyleSurface, credit: usize) {
    if credit == 0 {
        return;
    }
    if let Some(frame) = state.module_stack.last_mut() {
        frame.const_assert_count = frame.const_assert_count.saturating_add(credit);
    }
}

fn record_limit_const(
    state: &mut TigerStyleSurface,
    cx: &EarlyContext<'_>,
    span: Span,
    name: &str,
) {
    if span.from_expansion() || !is_core_span(cx, span) || !is_limit_const_name(name) {
        return;
    }
    let Some(frame) = state.module_stack.last_mut() else {
        return;
    };
    if frame.first_limit_span.is_none() {
        frame.first_limit_span = Some(span);
        frame.first_limit_name = Some(name.to_owned());
    }
}

fn finish_module_frame(cx: &EarlyContext<'_>, frame: &ModuleFrame) {
    if !needs_const_invariant(frame.first_limit_span.is_some(), frame.const_assert_count) {
        return;
    }
    let Some(span) = frame.first_limit_span else {
        return;
    };
    let name = frame.first_limit_name.as_deref().map_or("constant", |value| value);
    emit_const_invariant(cx, span, name);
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
                .help("assert preconditions, postconditions, and invariants (minimum 2 assertions per non-trivial function)");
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

fn is_core_span(cx: &EarlyContext<'_>, span: Span) -> bool {
    let source_map = cx.sess().source_map();
    let filename = source_map.span_to_filename(span);
    let display = filename.prefer_remapped_unconditionally().to_string();
    is_core_source_path(&display)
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
    let markers = ["/src/core/", "/src/domain/", "-core/src/", "-flow/src/"];
    markers.iter().any(|marker| normalized.contains(marker))
        || normalized.starts_with("src/core/")
        || normalized.starts_with("src/domain/")
}

pub(crate) fn is_limit_const_name(name: &str) -> bool {
    let prefixes = ["MAX_", "MIN_", "ATT3_MAX_"];
    let suffixes = ["_MAX", "_MIN", "_LIMIT", "_CAP", "_BYTES", "_SIZE", "_LEN", "_COUNT"];
    prefixes.iter().any(|prefix| name.starts_with(prefix))
        || suffixes.iter().any(|suffix| name.ends_with(suffix))
}

pub(crate) fn assertion_credit(macro_name: &str) -> usize {
    match macro_name {
        "assert" | "assert_eq" | "assert_ne" | "debug_assert" | "debug_assert_eq"
        | "debug_assert_ne" | "const_assert_size" => 1,
        "assert_pair" => 2,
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
        check(is_core_source_path("src/core/state.rs"), "src/core")?;
        check(is_core_source_path("src/domain/order.rs"), "src/domain")?;
        check(!is_core_source_path("crates/scarlett-runtime/src/flow/store/turn.rs"), "runtime")?;
        check(!is_core_source_path("crates/scarlett-server/src/main.rs"), "server")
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
    fn assertion_credit_counts_standard_and_pair_macros() -> Result<(), &'static str> {
        check(assertion_credit("assert") == 1, "assert")?;
        check(assertion_credit("debug_assert") == 1, "debug_assert")?;
        check(assertion_credit("assert_eq") == 1, "assert_eq")?;
        check(assertion_credit("assert_pair") == 2, "assert_pair")?;
        check(assertion_credit("const_assert_size") == 1, "const_assert_size")?;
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
