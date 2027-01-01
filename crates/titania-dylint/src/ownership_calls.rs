use rustc_errors::DiagDecorator;
use rustc_hir::{Expr, ExprKind, Node, def::DefKind, def_id::DefId};
use rustc_lint::{LateContext, LintContext};
use rustc_middle::ty::{Ty, TyKind};
use rustc_session::declare_lint;
use rustc_span::{Span, sym};

use crate::{ownership_surface, test_scope::in_test_module};

declare_lint! {
    pub OWNERSHIP_EXPLICIT_CLONE,
    Forbid,
    "OWNERSHIP_EXPLICIT_CLONE: borrow or transfer ownership instead of duplicating a value"
}

declare_lint! {
    pub OWNERSHIP_RESOURCE_LEAK,
    Forbid,
    "OWNERSHIP_RESOURCE_LEAK: retain a bounded owner instead of bypassing resource destruction"
}

pub(crate) fn check<'tcx>(cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>, depth: usize) {
    let Some(id) = resolved_function(cx, expr) else { return };
    if id.is_local() || !matches!(cx.tcx.crate_name(id.krate).as_str(), "std" | "core" | "alloc") {
        return;
    }
    let name = cx.tcx.item_name(id);
    let operation = name.as_str();
    if !is_shortcut(cx, expr, operation)
        || expr.span.in_derive_expansion()
        || in_test_module(cx, expr.hir_id)
    {
        return;
    }
    let site = expr.span.source_callsite();
    match operation {
        "drop" => check_drop(cx, expr, id, site),
        "forget" | "forget_unsized" | "leak" => emit_leak(cx, site, operation),
        "clone" if copies_value(cx, expr) => ownership_surface::emit_clone_on_copy(cx, site),
        _ if depth > 0 => ownership_surface::emit_clone_in_loop(cx, site),
        _ => emit_clone(cx, site, operation),
    }
}

fn resolved_function(cx: &LateContext<'_>, expr: &Expr<'_>) -> Option<DefId> {
    match expr.kind {
        ExprKind::MethodCall(..) => cx.typeck_results().type_dependent_def_id(expr.hir_id),
        ExprKind::Path(ref path) => {
            let id = cx.qpath_res(path, expr.hir_id).opt_def_id()?;
            matches!(cx.tcx.def_kind(id), DefKind::Fn | DefKind::AssocFn).then_some(id)
        }
        _ => None,
    }
}

fn is_shortcut<'tcx>(cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>, operation: &str) -> bool {
    if matches!(operation, "to_string" | "from" | "into") {
        return copies_borrow(cx, expr, operation);
    }
    matches!(
        operation,
        "clone"
            | "clone_from"
            | "clone_into"
            | "cloned"
            | "clone_from_slice"
            | "to_owned"
            | "to_vec"
            | "to_vec_in"
            | "extend_from_slice"
            | "extend_from_within"
            | "forget"
            | "forget_unsized"
            | "leak"
            | "drop"
    )
}

fn copies_borrow<'tcx>(cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>, operation: &str) -> bool {
    let mut types = cx.typeck_results().node_args(expr.hir_id).types();
    let Some(receiver) = types.next() else { return false };
    if operation == "to_string" {
        return is_text(cx, receiver.peel_refs());
    }
    let Some(other) = types.next() else { return false };
    let (source, target) = if operation == "from" { (other, receiver) } else { (receiver, other) };
    if !source.is_ref() {
        return false;
    }
    let borrowed = source.peel_refs();
    if is_text(cx, borrowed) && is_string(cx, target) {
        return true;
    }
    matches!(borrowed.kind(), TyKind::Slice(_) | TyKind::Array(..))
        && target.ty_adt_def().is_some_and(|adt| cx.tcx.is_diagnostic_item(sym::Vec, adt.did()))
}

fn is_text<'tcx>(cx: &LateContext<'tcx>, ty: Ty<'tcx>) -> bool {
    ty.is_str() || is_string(cx, ty)
}

fn is_string<'tcx>(cx: &LateContext<'tcx>, ty: Ty<'tcx>) -> bool {
    #[rustversion::since(2026-08-20)]
    use rustc_attr_ir::LangItem;
    #[rustversion::before(2026-08-20)]
    use rustc_hir::LangItem;
    ty.ty_adt_def().is_some_and(|adt| cx.tcx.is_lang_item(adt.did(), LangItem::String))
}

fn copies_value<'tcx>(cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) -> bool {
    if matches!(expr.kind, ExprKind::MethodCall(..)) {
        return cx
            .tcx
            .type_is_copy_modulo_regions(cx.typing_env(), cx.typeck_results().expr_ty(expr));
    }
    let Node::Expr(output) = cx.tcx.hir_node(cx.tcx.parent_hir_id(expr.hir_id)) else {
        return false;
    };
    if !matches!(output.kind, ExprKind::Call(f, _) if f.hir_id == expr.hir_id) {
        return false;
    }
    cx.tcx.type_is_copy_modulo_regions(cx.typing_env(), cx.typeck_results().expr_ty(output))
}

fn check_drop<'tcx>(cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>, id: DefId, site: Span) {
    if !cx.tcx.is_diagnostic_item(sym::mem_drop, id) {
        return;
    }
    if let Some(ty) = crate::compiler::first_type(cx.typeck_results().expr_ty(expr))
        && !ty.is_ref()
        && ownership_surface::is_core_result(cx, ty)
    {
        ownership_surface::emit_silent_result_drop(cx, site);
    }
}

fn emit_clone(cx: &LateContext<'_>, site: Span, operation: &str) {
    cx.emit_span_lint(
        OWNERSHIP_EXPLICIT_CLONE,
        site,
        DiagDecorator(|diag| {
            let _diagnostic = diag
                .primary_message(format!(
                    "OWNERSHIP_EXPLICIT_CLONE: `{operation}` duplicates a production value"
                ))
                .help("borrow the source, iterate by reference or transfer ownership once");
        }),
    );
}

fn emit_leak(cx: &LateContext<'_>, site: Span, operation: &str) {
    cx.emit_span_lint(
        OWNERSHIP_RESOURCE_LEAK,
        site,
        DiagDecorator(|diag| {
            let _diagnostic = diag
                .primary_message(format!(
                    "OWNERSHIP_RESOURCE_LEAK: `{operation}` bypasses resource destruction"
                ))
                .help("return the owner or keep it in a bounded scope with explicit cleanup");
        }),
    );
}
