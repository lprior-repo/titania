use std::collections::HashSet;

use rustc_ast::{ExprKind, Item, ItemKind, MacCall};
use rustc_errors::DiagDecorator;
use rustc_hir::Expr;
use rustc_lint::{EarlyContext, EarlyLintPass, LateContext, LateLintPass, LintContext, LintStore};
use rustc_session::{declare_lint, impl_lint_pass};
use rustc_span::{ExpnData, Span, def_id::DefId};

use crate::test_scope::{in_test_module, is_cfg_test_module};

declare_lint! {
    pub HOLZMAN_PANIC_PANIC,
    Forbid,
    "HOLZMAN_PANIC_PANIC: replace panic! with typed failure"
}

declare_lint! {
    pub HOLZMAN_PANIC_ASSERT,
    Forbid,
    "HOLZMAN_PANIC_ASSERT: replace assert! with typed validation"
}

declare_lint! {
    pub HOLZMAN_PANIC_ASSERT_EQ,
    Forbid,
    "HOLZMAN_PANIC_ASSERT_EQ: replace assert_eq! with typed validation"
}

declare_lint! {
    pub HOLZMAN_PANIC_ASSERT_NE,
    Forbid,
    "HOLZMAN_PANIC_ASSERT_NE: replace assert_ne! with typed validation"
}

declare_lint! {
    pub HOLZMAN_PANIC_TODO,
    Forbid,
    "HOLZMAN_PANIC_TODO: replace todo! with implemented behavior"
}

declare_lint! {
    pub HOLZMAN_PANIC_UNIMPLEMENTED,
    Forbid,
    "HOLZMAN_PANIC_UNIMPLEMENTED: replace unimplemented! with implemented behavior"
}

declare_lint! {
    pub HOLZMAN_PANIC_UNREACHABLE,
    Forbid,
    "HOLZMAN_PANIC_UNREACHABLE: replace unreachable! with typed impossible-state modeling"
}

declare_lint! {
    pub HOLZMAN_PANIC_DBG,
    Forbid,
    "HOLZMAN_PANIC_DBG: remove dbg! debug surface"
}

#[derive(Default)]
struct PanicSurface {
    test_module_depth: usize,
    compile_time_assert: Option<Span>,
}

impl_lint_pass!(PanicSurface => [
    HOLZMAN_PANIC_PANIC,
    HOLZMAN_PANIC_ASSERT,
    HOLZMAN_PANIC_ASSERT_EQ,
    HOLZMAN_PANIC_ASSERT_NE,
    HOLZMAN_PANIC_TODO,
    HOLZMAN_PANIC_UNIMPLEMENTED,
    HOLZMAN_PANIC_UNREACHABLE,
    HOLZMAN_PANIC_DBG,
]);

impl EarlyLintPass for PanicSurface {
    fn check_item(&mut self, _cx: &EarlyContext<'_>, item: &Item) {
        self.test_module_depth =
            self.test_module_depth.saturating_add(usize::from(is_cfg_test_module(item)));
        self.compile_time_assert = compile_time_assert_site(item);
    }

    fn check_item_post(&mut self, _cx: &EarlyContext<'_>, item: &Item) {
        self.test_module_depth =
            self.test_module_depth.saturating_sub(usize::from(is_cfg_test_module(item)));
    }

    fn check_mac(&mut self, cx: &EarlyContext<'_>, mac: &MacCall) {
        let check = self.compile_time_assert.take() != Some(mac.span())
            && outside_test_module(self.test_module_depth);
        let _emitted = check.then(|| emit_macro_policy(cx, mac));
    }
}

pub(crate) fn compile_time_assert_site(item: &Item) -> Option<Span> {
    let ItemKind::Const(value) = &item.kind else {
        return None;
    };
    let ExprKind::MacCall(mac) = &value.rhs_kind.expr()?.kind else {
        return None;
    };
    (value.ident.as_str() == "_"
        && crate::tigerstyle_surface::mac_final_name(mac) == Some("assert"))
    .then(|| mac.span())
}

#[derive(Default)]
struct ExpandedPanicSurface {
    reported: HashSet<Span>,
}

impl_lint_pass!(ExpandedPanicSurface => [
    HOLZMAN_PANIC_PANIC,
    HOLZMAN_PANIC_ASSERT,
    HOLZMAN_PANIC_ASSERT_EQ,
    HOLZMAN_PANIC_ASSERT_NE,
    HOLZMAN_PANIC_TODO,
    HOLZMAN_PANIC_UNIMPLEMENTED,
    HOLZMAN_PANIC_UNREACHABLE,
    HOLZMAN_PANIC_DBG,
]);

impl<'tcx> LateLintPass<'tcx> for ExpandedPanicSurface {
    fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
        emit_expanded_policy(cx, expr, &mut self.reported);
    }
}

fn emit_expanded_policy(cx: &LateContext<'_>, expr: &Expr<'_>, reported: &mut HashSet<Span>) {
    if !expr.span.from_expansion() || in_test_module(cx, expr.hir_id) {
        return;
    }
    let written = expr.span.macro_backtrace().filter_map(|expansion| {
        locally_written_std_macro(cx, &expansion).map(|name| (name, expansion.call_site))
    });
    let runtime = written
        .filter(|(_, site)| reported.insert(*site))
        .filter(|(name, site)| name != "assert" || !is_compile_time_assert(cx, expr, *site));
    for (name, site) in runtime {
        emit_named(cx, &name, site);
    }
}

fn is_compile_time_assert(cx: &LateContext<'_>, expr: &Expr<'_>, site: Span) -> bool {
    let owner = cx.tcx.hir_enclosing_body_owner(expr.hir_id);
    let rustc_hir::Node::Item(item) = cx.tcx.hir_node_by_def_id(owner) else {
        return false;
    };
    matches!(item.kind, rustc_hir::ItemKind::Const(ident, ..) if ident.as_str() == "_")
        && cx.tcx.hir_body_owned_by(owner).value.span.source_callsite() == site
}

fn locally_written_std_macro(cx: &LateContext<'_>, expansion: &ExpnData) -> Option<String> {
    let site = expansion.call_site.ctxt();
    let local = site.is_root() || site.outer_expn_data().macro_def_id.is_some_and(DefId::is_local);
    let definition = expansion.macro_def_id.filter(|_| local)?;
    matches!(cx.tcx.crate_name(definition.krate).as_str(), "core" | "std")
        .then(|| cx.tcx.item_name(definition).to_string())
}

pub(crate) fn register(lint_store: &mut LintStore) {
    lint_store.register_lints(&[
        HOLZMAN_PANIC_PANIC,
        HOLZMAN_PANIC_ASSERT,
        HOLZMAN_PANIC_ASSERT_EQ,
        HOLZMAN_PANIC_ASSERT_NE,
        HOLZMAN_PANIC_TODO,
        HOLZMAN_PANIC_UNIMPLEMENTED,
        HOLZMAN_PANIC_UNREACHABLE,
        HOLZMAN_PANIC_DBG,
    ]);
    lint_store.register_pre_expansion_pass(|| -> Box<dyn EarlyLintPass> {
        Box::new(PanicSurface::default())
    });
    lint_store.register_late_pass(|_| Box::new(ExpandedPanicSurface::default()));
}

const fn outside_test_module(test_module_depth: usize) -> bool {
    test_module_depth == 0
}

fn emit_macro_policy(cx: &EarlyContext<'_>, mac: &MacCall) {
    if let Some(name) = crate::tigerstyle_surface::mac_final_name(mac) {
        emit_named(cx, name, mac.span());
    }
}

fn emit_named(cx: &impl LintContext, name: &str, span: Span) {
    match name {
        "panic" => emit_panic(cx, span),
        "assert" => emit_assert(cx, span),
        "assert_eq" => emit_assert_eq(cx, span),
        "assert_ne" => emit_assert_ne(cx, span),
        "todo" => emit_todo(cx, span),
        "unimplemented" => emit_unimplemented(cx, span),
        "unreachable" => emit_unreachable(cx, span),
        "dbg" => emit_dbg(cx, span),
        _ => (),
    }
}

fn emit_panic(cx: &impl LintContext, span: Span) {
    cx.emit_span_lint(
        HOLZMAN_PANIC_PANIC,
        span,
        DiagDecorator(|diag| {
            let _decorated = diag
                .primary_message("HOLZMAN_PANIC_PANIC: replace panic! with typed failure")
                .help(
                    "return an explicit error or model the invariant as an unconstructable state",
                );
        }),
    );
}

fn emit_assert(cx: &impl LintContext, span: Span) {
    cx.emit_span_lint(
        HOLZMAN_PANIC_ASSERT,
        span,
        DiagDecorator(|diag| {
            let _decorated = diag
                .primary_message("HOLZMAN_PANIC_ASSERT: replace assert! with typed validation")
                .help("validate at construction boundaries and return typed errors");
        }),
    );
}

fn emit_assert_eq(cx: &impl LintContext, span: Span) {
    cx.emit_span_lint(
        HOLZMAN_PANIC_ASSERT_EQ,
        span,
        DiagDecorator(|diag| {
            let _decorated = diag
                .primary_message(
                    "HOLZMAN_PANIC_ASSERT_EQ: replace assert_eq! with typed validation",
                )
                .help("compare explicitly and return a typed domain error");
        }),
    );
}

fn emit_assert_ne(cx: &impl LintContext, span: Span) {
    cx.emit_span_lint(
        HOLZMAN_PANIC_ASSERT_NE,
        span,
        DiagDecorator(|diag| {
            let _decorated = diag
                .primary_message(
                    "HOLZMAN_PANIC_ASSERT_NE: replace assert_ne! with typed validation",
                )
                .help("compare explicitly and return a typed domain error");
        }),
    );
}

fn emit_todo(cx: &impl LintContext, span: Span) {
    cx.emit_span_lint(
        HOLZMAN_PANIC_TODO,
        span,
        DiagDecorator(|diag| {
            let _decorated = diag
                .primary_message("HOLZMAN_PANIC_TODO: replace todo! with implemented behavior")
                .help("finish the branch or return an explicit unsupported-operation error");
        }),
    );
}

fn emit_unimplemented(cx: &impl LintContext, span: Span) {
    cx.emit_span_lint(
        HOLZMAN_PANIC_UNIMPLEMENTED,
        span,
        DiagDecorator(|diag| {
            let _decorated = diag
                .primary_message(
                    "HOLZMAN_PANIC_UNIMPLEMENTED: replace unimplemented! with implemented behavior",
                )
                .help("finish the branch or return an explicit unsupported-operation error");
        }),
    );
}

fn emit_unreachable(cx: &impl LintContext, span: Span) {
    cx.emit_span_lint(
        HOLZMAN_PANIC_UNREACHABLE,
        span,
        DiagDecorator(|diag| {
            let _decorated = diag
                .primary_message("HOLZMAN_PANIC_UNREACHABLE: replace unreachable! with typed impossible-state modeling")
                .help("encode impossible states in the type system or return a typed invariant error");
        }),
    );
}

fn emit_dbg(cx: &impl LintContext, span: Span) {
    cx.emit_span_lint(
        HOLZMAN_PANIC_DBG,
        span,
        DiagDecorator(|diag| {
            let _decorated = diag
                .primary_message("HOLZMAN_PANIC_DBG: remove dbg! debug surface")
                .help("use structured tracing or typed diagnostics at the shell boundary");
        }),
    );
}
