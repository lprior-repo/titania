use rustc_errors::DiagDecorator;
use rustc_hir::{Expr, ExprKind, def::DefKind, def_id::DefId};
use rustc_lint::{LateContext, LateLintPass, LintContext, LintStore};
use rustc_middle::ty::TyKind;
use rustc_session::{declare_lint, impl_lint_pass};

use crate::{test_scope::in_test_module, tigerstyle_surface::is_core_span};

declare_lint! {
    pub TIGERSTYLE_UNBOUNDED_CHANNEL,
    Forbid,
    "TIGERSTYLE_UNBOUNDED_CHANNEL: require a channel capacity and explicit backpressure"
}

declare_lint! {
    pub TIGERSTYLE_INDIRECT_CALL,
    Deny,
    "TIGERSTYLE_INDIRECT_CALL: opaque dispatch prevents a closed call graph in deterministic core"
}

struct Resources;

impl_lint_pass!(Resources => [TIGERSTYLE_UNBOUNDED_CHANNEL, TIGERSTYLE_INDIRECT_CALL]);

pub(crate) fn register(store: &mut LintStore) {
    store.register_lints(&[TIGERSTYLE_UNBOUNDED_CHANNEL, TIGERSTYLE_INDIRECT_CALL]);
    store.register_late_pass(|_| Box::new(Resources));
}

impl<'tcx> LateLintPass<'tcx> for Resources {
    fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
        check_resource(cx, expr);
    }
}

fn check_resource<'tcx>(cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    let rule = match expr.kind {
        ExprKind::Path(ref path)
            if cx.qpath_res(path, expr.hir_id).opt_def_id().is_some_and(|id| unbounded(cx, id)) =>
        {
            TIGERSTYLE_UNBOUNDED_CHANNEL
        }
        ExprKind::Call(callee, _) if opaque(cx, callee) => TIGERSTYLE_INDIRECT_CALL,
        ExprKind::MethodCall(_, receiver, ..) if dynamic(cx, receiver) => TIGERSTYLE_INDIRECT_CALL,
        _ => return,
    };
    let site = expr.span.source_callsite();
    if in_test_module(cx, expr.hir_id) || expr.span.in_derive_expansion() {
        return;
    }
    if std::ptr::eq(rule, TIGERSTYLE_INDIRECT_CALL) && !is_core_span(cx, site) {
        return;
    }
    cx.emit_span_lint(
        rule,
        site,
        DiagDecorator(|diag| {
            let _message = diag.primary_message(rule.desc);
        }),
    );
}

fn unbounded(cx: &LateContext<'_>, id: DefId) -> bool {
    if id.is_local() || !matches!(cx.tcx.def_kind(id), DefKind::Fn) {
        return false;
    }
    match (cx.tcx.crate_name(id.krate).as_str(), cx.tcx.item_name(id).as_str()) {
        ("std", "channel") => cx.tcx.def_path_str(id).ends_with("::sync::mpsc::channel"),
        ("tokio", "unbounded_channel") => cx.tcx.def_path_str(id).contains("::mpsc::"),
        ("crossbeam_channel" | "flume" | "async_channel" | "futures_channel", "unbounded") => true,
        _ => false,
    }
}

fn opaque<'tcx>(cx: &LateContext<'tcx>, callee: &'tcx Expr<'tcx>) -> bool {
    matches!(
        cx.typeck_results().expr_ty(callee).peel_refs().kind(),
        TyKind::FnPtr(..) | TyKind::Dynamic(..)
    )
}

fn dynamic<'tcx>(cx: &LateContext<'tcx>, receiver: &'tcx Expr<'tcx>) -> bool {
    matches!(cx.typeck_results().expr_ty_adjusted(receiver).peel_refs().kind(), TyKind::Dynamic(..))
}
