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

fn direct_target<'tcx>(cx: &LateContext<'tcx>, func: &'tcx Expr<'tcx>) -> Option<LocalDefId> {
    match cx.maybe_typeck_results()?.expr_ty(func).peel_refs().kind() {
        ty::FnDef(id, _) | ty::Closure(id, _) => id.as_local(),
        _ => None,
    }
}

fn target<'tcx>(cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) -> Option<LocalDefId> {
    match expr.kind {
        ExprKind::Call(func, _) => direct_target(cx, func),
        ExprKind::MethodCall(..) => {
            cx.maybe_typeck_results()?.type_dependent_def_id(expr.hir_id)?.as_local()
        }
        _ => None,
    }
}

impl<'tcx> LateLintPass<'tcx> for Recursion {
    fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
        record(self, cx, expr);
    }
    fn check_crate_post(&mut self, cx: &LateContext<'tcx>) {
        visit_cycles(self, |call| report_cycle(cx, call));
    }
}
fn record<'tcx>(graph: &mut Recursion, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    let Some(target) = target(cx, expr) else { return };
    let caller = cx.tcx.hir_enclosing_body_owner(expr.hir_id);
    let span = expr.span.source_callsite();
    if !matches!(cx.tcx.def_kind(caller), DefKind::Fn | DefKind::AssocFn | DefKind::Closure)
        || !is_core_span(cx, span)
        || in_test_module(cx, expr.hir_id)
    {
        return;
    }
    let edges = graph.calls.entry(caller).or_default();
    if edges.is_empty() {
        graph.roots.push(caller);
    }
    edges.push(Call { target, site: expr.hir_id, span });
}

fn report_cycle(cx: &LateContext<'_>, call: &Call) {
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
}

enum Visit {
    Active,
    Finished,
}

fn visit_cycles(graph: &Recursion, mut report: impl FnMut(&Call)) {
    let mut states = HashMap::new();
    graph.roots.iter().copied().for_each(|root| visit_root(graph, root, &mut states, &mut report));
}

type Frame<'a> = (LocalDefId, std::slice::Iter<'a, Call>);

fn enter<'a>(
    graph: &'a Recursion,
    node: LocalDefId,
    states: &mut HashMap<LocalDefId, Visit>,
    stack: &mut Vec<Frame<'a>>,
) {
    let _previous = states.insert(node, Visit::Active);
    let calls = graph.calls.get(&node).map_or_else(|| [].as_slice(), Vec::as_slice);
    stack.push((node, calls.iter()));
}

fn visit_root(
    graph: &Recursion,
    root: LocalDefId,
    states: &mut HashMap<LocalDefId, Visit>,
    report: &mut impl FnMut(&Call),
) {
    if states.contains_key(&root) {
        return;
    }
    let mut stack = Vec::new();
    enter(graph, root, states, &mut stack);
    while let Some(frame) = stack.pop() {
        advance(graph, frame, states, &mut stack, report);
    }
}

fn advance<'a>(
    graph: &'a Recursion,
    (node, mut remaining): Frame<'a>,
    states: &mut HashMap<LocalDefId, Visit>,
    stack: &mut Vec<Frame<'a>>,
    report: &mut impl FnMut(&Call),
) {
    let Some(call) = remaining.next() else {
        let _previous = states.insert(node, Visit::Finished);
        return;
    };
    stack.push((node, remaining));
    match states.get(&call.target) {
        Some(Visit::Active) => report(call),
        Some(Visit::Finished) => (),
        None => enter(graph, call.target, states, stack),
    }
}
