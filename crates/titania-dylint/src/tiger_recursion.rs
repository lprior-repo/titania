use crate::{test_scope::in_test_module, tigerstyle_surface::is_core_span};
use rustc_errors::DiagDecorator;
use rustc_hir::{Expr, ExprKind, HirId, def::DefKind, def_id::LocalDefId};
use rustc_lint::{LateContext, LateLintPass, LintStore};
use rustc_middle::ty;
use rustc_session::{declare_lint, impl_lint_pass};
use rustc_span::Span;
use std::collections::HashMap;

declare_lint! {
    pub TIGERSTYLE_RECURSION,
    Deny,
    "TIGERSTYLE_RECURSION: recursive call cycle in core"
}

struct Call {
    target: LocalDefId,
    site: HirId,
    span: Span,
}

#[derive(Default)]
struct Recursion {
    calls: HashMap<LocalDefId, Vec<Call>>,
    roots: Vec<LocalDefId>,
}

impl_lint_pass!(Recursion => [TIGERSTYLE_RECURSION]);

pub(crate) fn register(store: &mut LintStore) {
    store.register_lints(&[TIGERSTYLE_RECURSION]);
    store.register_late_pass(|_| Box::<Recursion>::default());
}

fn target<'tcx>(cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) -> Option<LocalDefId> {
    match expr.kind {
        ExprKind::Call(func, _) => {
            let ty::FnDef(id, _) = cx.maybe_typeck_results()?.expr_ty(func).kind() else {
                return None;
            };
            id.as_local()
        }
        ExprKind::MethodCall(..) => {
            cx.maybe_typeck_results()?.type_dependent_def_id(expr.hir_id)?.as_local()
        }
        _ => None,
    }
}

impl<'tcx> LateLintPass<'tcx> for Recursion {
    fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
        let Some(target) = target(cx, expr) else { return };
        let caller = cx.tcx.hir_enclosing_body_owner(expr.hir_id);
        let span = expr.span.source_callsite();
        if !matches!(cx.tcx.def_kind(caller), DefKind::Fn | DefKind::AssocFn)
            || !is_core_span(cx, span)
            || in_test_module(cx, expr.hir_id)
        {
            return;
        }
        let edges = self.calls.entry(caller).or_default();
        if edges.is_empty() {
            self.roots.push(caller);
        }
        edges.push(Call { target, site: expr.hir_id, span });
    }

    fn check_crate_post(&mut self, cx: &LateContext<'tcx>) {
        self.visit_cycles(|call| {
            cx.tcx.emit_node_span_lint(
                TIGERSTYLE_RECURSION,
                call.site,
                call.span,
                DiagDecorator(|diag| {
                    let _diagnostic = diag
                        .primary_message(format!(
                            "TIGERSTYLE_RECURSION: call to `{}` closes a recursive cycle",
                            cx.tcx.def_path_str(call.target)
                        ))
                        .help("replace recursion with bounded iteration");
                }),
            );
        });
    }
}

enum Visit {
    Active,
    Finished,
}

impl Recursion {
    fn visit_cycles(&self, mut report: impl FnMut(&Call)) {
        let mut states = HashMap::new();
        let edges = |id| self.calls.get(&id).into_iter().flatten();
        self.roots.iter().copied().for_each(|root| {
            if states.contains_key(&root) {
                return;
            }
            let _previous = states.insert(root, Visit::Active);
            let mut stack = vec![(root, edges(root))];
            while let Some((node, remaining)) = stack.last_mut() {
                let Some(call) = remaining.next() else {
                    let _previous = states.insert(*node, Visit::Finished);
                    let _frame = stack.pop();
                    continue;
                };
                match states.get(&call.target) {
                    Some(Visit::Active) => report(call),
                    Some(Visit::Finished) => (),
                    None => {
                        let _previous = states.insert(call.target, Visit::Active);
                        stack.push((call.target, edges(call.target)));
                    }
                }
            }
        });
    }
}
