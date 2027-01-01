use rustc_errors::DiagDecorator;
use rustc_hir::{Expr, ExprKind, def::DefKind, def_id::DefId};
use rustc_lint::{LateContext, LateLintPass, LintContext, LintStore};
use rustc_session::{declare_lint, impl_lint_pass};
use rustc_span::sym;

use crate::{test_scope::in_test_module, tigerstyle_surface::is_core_span};

declare_lint! {
    pub TIGERSTYLE_DEFAULTS,
    Deny,
    "TIGERSTYLE_DEFAULTS: make deterministic core initialization and recovery explicit"
}

struct TigerDefaults;

impl_lint_pass!(TigerDefaults => [TIGERSTYLE_DEFAULTS]);

pub(crate) fn register(store: &mut LintStore) {
    store.register_lints(&[TIGERSTYLE_DEFAULTS]);
    store.register_late_pass(|_| Box::new(TigerDefaults));
}

impl<'tcx> LateLintPass<'tcx> for TigerDefaults {
    fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
        check_default(cx, expr);
    }
}

fn check_default<'tcx>(cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    let id = match expr.kind {
        ExprKind::Path(ref path) => cx.qpath_res(path, expr.hir_id).opt_def_id(),
        ExprKind::MethodCall(..) => cx.typeck_results().type_dependent_def_id(expr.hir_id),
        _ => None,
    };
    let Some(id) = id else { return };
    if !uses_default(cx, id) {
        return;
    }
    let site = expr.span.source_callsite();
    if !is_core_span(cx, site) || in_test_module(cx, expr.hir_id) {
        return;
    }
    cx.emit_span_lint(
        TIGERSTYLE_DEFAULTS,
        site,
        DiagDecorator(|diag| {
            let _diagnostic = diag
                .primary_message("TIGERSTYLE_DEFAULTS: implicit default in deterministic core")
                .help("choose an explicit initial value or handle the missing value directly");
        }),
    );
}

fn uses_default(cx: &LateContext<'_>, id: DefId) -> bool {
    let tcx = cx.tcx;
    if id.is_local() || tcx.def_kind(id) != DefKind::AssocFn {
        return false;
    }
    tcx.is_diagnostic_item(sym::default_fn, id)
        || matches!(tcx.crate_name(id.krate).as_str(), "core" | "std" | "alloc")
            && matches!(
                tcx.item_name(id).as_str(),
                "unwrap_or_default" | "map_or_default" | "get_or_insert_default" | "or_default"
            )
            && tcx.inherent_impl_of_assoc(id).is_some()
}
