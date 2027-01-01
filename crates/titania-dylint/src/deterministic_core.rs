use rustc_errors::DiagDecorator;
use rustc_hir::{Expr, ExprKind};
use rustc_lint::{LateContext, LateLintPass, LintContext, LintStore};
use rustc_session::{declare_lint, impl_lint_pass};

use crate::{test_scope::in_test_module, tigerstyle_surface::is_core_span};

declare_lint! {
    pub TIGERSTYLE_NONDETERMINISM,
    Forbid,
    "TIGERSTYLE_NONDETERMINISM: keep clocks, process effects and random hash state outside the core"
}

struct DeterministicCore;

impl_lint_pass!(DeterministicCore => [TIGERSTYLE_NONDETERMINISM]);

pub(crate) fn register(store: &mut LintStore) {
    store.register_lints(&[TIGERSTYLE_NONDETERMINISM]);
    store.register_late_pass(|_| Box::new(DeterministicCore));
}

impl<'tcx> LateLintPass<'tcx> for DeterministicCore {
    fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
        check_effect(cx, expr);
    }
}

fn check_effect<'tcx>(cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    let ExprKind::Path(ref path) = expr.kind else { return };
    let Some(id) = cx.qpath_res(path, expr.hir_id).opt_def_id() else { return };
    if id.is_local() || cx.tcx.crate_name(id.krate).as_str() != "std" {
        return;
    }
    let name = cx.tcx.def_path_str(id);
    let Some(help) = effect(&name) else { return };
    let site = expr.span.source_callsite();
    if !is_core_span(cx, site) || in_test_module(cx, expr.hir_id) {
        return;
    }
    cx.emit_span_lint(
        TIGERSTYLE_NONDETERMINISM,
        site,
        DiagDecorator(|diag| {
            let _diagnostic = diag
                .primary_message(format!(
                    "TIGERSTYLE_NONDETERMINISM: `{name}` in deterministic core"
                ))
                .help(help);
        }),
    );
}

fn effect(name: &str) -> Option<&'static str> {
    match name {
        "std::time::Instant::now" | "std::time::SystemTime::now" => {
            Some("inject time at the boundary")
        }
        "std::env::set_var" | "std::env::remove_var" | "std::thread::spawn" => {
            Some("move process effects into the I/O layer")
        }
        "std::hash::RandomState::new"
        | "std::collections::HashMap::<K, V>::new"
        | "std::collections::HashMap::<K, V>::with_capacity"
        | "std::collections::HashSet::<T>::new"
        | "std::collections::HashSet::<T>::with_capacity" => {
            Some("use an ordered collection or supply deterministic state")
        }
        _ => None,
    }
}
