use rustc_errors::DiagDecorator;
use rustc_hir::{Expr, ExprKind, MatchSource};
use rustc_lint::{LateContext, LateLintPass, LintContext, LintStore};
use rustc_middle::ty::Ty;
use rustc_session::{declare_lint, impl_lint_pass};

use crate::{test_scope::in_test_module, tigerstyle_surface::is_core_span};

declare_lint! {
    pub TIGERSTYLE_UNBOUNDED_ITERATION,
    Deny,
    "TIGERSTYLE_UNBOUNDED_ITERATION: bound open iterator consumption in core"
}

struct TigerBounds;

impl_lint_pass!(TigerBounds => [TIGERSTYLE_UNBOUNDED_ITERATION]);

pub(crate) fn register(store: &mut LintStore) {
    store.register_lints(&[TIGERSTYLE_UNBOUNDED_ITERATION]);
    store.register_late_pass(|_| Box::new(TigerBounds));
}

impl<'tcx> LateLintPass<'tcx> for TigerBounds {
    fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
        check_bounds(cx, expr);
    }
}

fn check_bounds<'tcx>(cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    let Some(input) = consumed_input(expr) else { return };
    let site = input.span.source_callsite();
    if !is_core_span(cx, site) || in_test_module(cx, expr.hir_id) {
        return;
    }
    let Some(types) = cx.maybe_typeck_results() else { return };
    if !open_source(cx, types.expr_ty(input)) || already_reported(cx, input) {
        return;
    }
    cx.emit_span_lint(
        TIGERSTYLE_UNBOUNDED_ITERATION,
        site,
        DiagDecorator(|diag| {
            let _diagnostic = diag
                .primary_message(
                    "TIGERSTYLE_UNBOUNDED_ITERATION: open iterator consumed without a bound",
                )
                .help("use a finite range or apply .take(limit) before consumption");
        }),
    );
}

fn consumed_input<'tcx>(expr: &'tcx Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
    match expr.kind {
        ExprKind::Match(call, _, MatchSource::ForLoopDesugar)
            if let ExprKind::Call(_, [input]) = call.kind
                && !matches!(input.kind, ExprKind::Struct(..)) =>
        {
            Some(input)
        }
        ExprKind::MethodCall(segment, receiver, ..)
            if matches!(
                segment.ident.name.as_str(),
                "collect"
                    | "count"
                    | "fold"
                    | "reduce"
                    | "sum"
                    | "product"
                    | "last"
                    | "for_each"
                    | "try_for_each"
                    | "try_fold"
                    | "partition"
                    | "unzip"
                    | "min"
                    | "max"
                    | "find"
                    | "any"
                    | "all"
                    | "position"
                    | "find_map"
                    | "max_by"
                    | "min_by"
                    | "min_by_key"
                    | "max_by_key"
            ) =>
        {
            Some(receiver)
        }
        _ => None,
    }
}

fn already_reported(cx: &LateContext<'_>, input: &Expr<'_>) -> bool {
    std::iter::successors(Some(input), |expr| match expr.kind {
        ExprKind::MethodCall(_, receiver, ..) => Some(receiver),
        _ => None,
    })
    .filter_map(|expr| match expr.kind {
        ExprKind::MethodCall(..) => cx.maybe_typeck_results()?.type_dependent_def_id(expr.hir_id),
        ExprKind::Call(func, _) if let ExprKind::Path(ref path) = func.kind => {
            cx.qpath_res(path, func.hir_id).opt_def_id()
        }
        _ => None,
    })
    .any(|id| {
        matches!(cx.tcx.crate_name(id.krate).as_str(), "core" | "std")
            && matches!(
                cx.tcx.item_name(id).as_str(),
                "repeat" | "repeat_with" | "cycle" | "successors" | "from_fn"
            )
            && cx.tcx.def_path_str(id).contains("iter::")
    })
}

fn open_source<'tcx>(cx: &LateContext<'tcx>, ty: Ty<'tcx>) -> bool {
    std::iter::successors(Some(ty.peel_refs()), |current| adapter_input(cx, *current))
        .any(|current| is_open_iterator(cx, current))
}

fn adapter_input<'tcx>(cx: &LateContext<'tcx>, current: Ty<'tcx>) -> Option<Ty<'tcx>> {
    let rustc_middle::ty::Adt(def, args) = *current.kind() else { return None };
    if cx.tcx.crate_name(def.did().krate).as_str() != "core" {
        return None;
    }
    match cx.tcx.item_name(def.did()).as_str() {
        "Map" | "Filter" | "FilterMap" | "Enumerate" | "Skip" | "SkipWhile" | "Inspect"
        | "StepBy" | "Cloned" | "Copied" | "Fuse" | "Peekable" | "FlatMap" | "Flatten" => {
            args.types().next().map(Ty::peel_refs)
        }
        _ => None,
    }
}

fn is_open_iterator<'tcx>(cx: &LateContext<'tcx>, current: Ty<'tcx>) -> bool {
    current.ty_adt_def().is_some_and(|def| {
        cx.tcx.crate_name(def.did().krate).as_str() == "core"
            && matches!(
                cx.tcx.item_name(def.did()).as_str(),
                "RangeFrom" | "Cycle" | "Repeat" | "RepeatWith" | "FromFn" | "Successors"
            )
    })
}
