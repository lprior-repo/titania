use rustc_errors::DiagDecorator;
use rustc_hir::{Expr, ExprKind, def_id::DefId};
use rustc_lint::{LateContext, LateLintPass, LintContext, LintStore};
use rustc_session::{declare_lint, impl_lint_pass};

use crate::{test_scope::in_test_module, tigerstyle_surface::is_core_span};

declare_lint! {
    pub TIGERSTYLE_RUNTIME_ALLOCATION,
    Deny,
    "TIGERSTYLE_RUNTIME_ALLOCATION: avoid explicit heap allocation in deterministic core"
}

struct TigerAlloc;

impl_lint_pass!(TigerAlloc => [TIGERSTYLE_RUNTIME_ALLOCATION]);

pub(crate) fn register(store: &mut LintStore) {
    store.register_lints(&[TIGERSTYLE_RUNTIME_ALLOCATION]);
    store.register_late_pass(|_| Box::new(TigerAlloc));
}

impl<'tcx> LateLintPass<'tcx> for TigerAlloc {
    fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
        check_allocation(cx, expr);
    }
}

fn check_allocation<'tcx>(cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    let Some(id) = callee(cx, expr) else { return };
    if id.is_local() || !matches!(cx.tcx.crate_name(id.krate).as_str(), "alloc" | "std" | "core") {
        return;
    }
    let site = expr.span.source_callsite();
    if !is_core_span(cx, site) || in_test_module(cx, expr.hir_id) {
        return;
    }
    let path = cx.tcx.def_path_str(id);
    if !allocates(cx, expr, &path) {
        return;
    }
    cx.emit_span_lint(
        TIGERSTYLE_RUNTIME_ALLOCATION,
        site,
        DiagDecorator(|diag| {
            let _diagnostic = diag
                .primary_message(format!(
                    "TIGERSTYLE_RUNTIME_ALLOCATION: `{path}` in deterministic core"
                ))
                .help("provide preallocated storage at the boundary or use a fixed-size buffer");
        }),
    );
}

fn callee<'tcx>(cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) -> Option<DefId> {
    match expr.kind {
        ExprKind::MethodCall(..) => cx.typeck_results().type_dependent_def_id(expr.hir_id),
        ExprKind::Call(function, _) => match cx.typeck_results().expr_ty(function).kind() {
            rustc_middle::ty::FnDef(id, _) => Some(*id),
            _ => None,
        },
        _ => None,
    }
}

fn allocates<'tcx>(cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>, path: &str) -> bool {
    let Some((owner, operation)) = path.rsplit_once("::") else { return false };
    match operation {
        "alloc" | "alloc_zeroed" | "realloc" | "allocate" | "allocate_zeroed" | "grow"
        | "grow_zeroed" => owner.contains("::alloc"),
        "push" | "push_str" | "push_front" | "push_back" | "insert" | "insert_str" | "resize"
        | "resize_with" | "extend" | "extend_from_slice" | "extend_from_within" | "append"
        | "split_off" | "shrink_to" | "shrink_to_fit" | "or_insert" | "or_insert_with"
        | "or_default" | "replace_range" => growing_owner(cx, expr),
        "from_utf16" => owner.ends_with("::string::String"),
        "from_elem" => owner.ends_with("::vec"),
        "format" => owner.ends_with("::fmt"),
        "new" | "new_in" | "pin" | "pin_in" | "try_pin" | "try_pin_in" => pointer(owner),
        name if name.starts_with("new_") || name.starts_with("try_new") => pointer(owner),
        name if name.contains("with_capacity")
            || name.starts_with("reserve")
            || name.starts_with("try_reserve") =>
        {
            collection(owner)
        }
        "from" | "from_iter" | "collect" | "to_owned" | "to_string" | "to_vec" | "to_vec_in"
        | "repeat" | "concat" | "join" | "from_utf16_lossy" => heap_result(cx, expr),
        _ => false,
    }
}

fn heap_result<'tcx>(cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) -> bool {
    let result = cx.typeck_results().expr_ty(expr);
    let Some(adt) = result.ty_adt_def() else { return false };
    let id = adt.did();
    if id.is_local() || !matches!(cx.tcx.crate_name(id.krate).as_str(), "alloc" | "std") {
        return false;
    }
    if let ExprKind::Call(_, [input]) = expr.kind
        && cx.typeck_results().expr_ty(input) == result
    {
        return false;
    }
    let path = cx.tcx.def_path_str(id);
    collection(&path) || pointer(&path)
}

fn pointer(owner: &str) -> bool {
    ["::boxed::Box", "::rc::Rc", "::sync::Arc"].iter().any(|name| owner.contains(name))
}

fn collection(owner: &str) -> bool {
    ["::vec::Vec", "::string::String", "::collections::", "::ffi::OsString", "::path::PathBuf"]
        .iter()
        .any(|name| owner.contains(name))
}

fn growing_owner<'tcx>(cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) -> bool {
    let (ExprKind::MethodCall(_, input, ..) | ExprKind::Call(_, [input, ..])) = expr.kind else {
        return false;
    };
    let ty = cx.typeck_results().expr_ty_adjusted(input).peel_refs();
    let Some(adt) = ty.ty_adt_def() else { return false };
    let id = adt.did();
    !id.is_local()
        && matches!(cx.tcx.crate_name(id.krate).as_str(), "alloc" | "std")
        && collection(&cx.tcx.def_path_str(id))
}
