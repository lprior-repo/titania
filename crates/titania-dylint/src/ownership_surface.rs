use std::collections::BTreeSet;

use rustc_errors::DiagDecorator;
use rustc_hir::{
    Expr as HirExpr, ExprKind as HirExprKind, FieldDef, FnDecl, HirId, Item, ItemKind, LetStmt,
    LocalSource, Pat, PatKind, Stmt, StmtKind, def::DefKind, intravisit::FnKind,
};
use rustc_lint::{LateContext, LateLintPass, LintContext, LintStore};
use rustc_middle::ty::{self, GenericArg, Ty, TyKind, TypeckResults};
use rustc_session::{declare_lint, impl_lint_pass};
use rustc_span::{Span, def_id::LocalDefId};

use crate::{
    ownership_calls::{self, OWNERSHIP_EXPLICIT_CLONE, OWNERSHIP_RESOURCE_LEAK},
    test_scope::in_test_module,
};

declare_lint! {
    pub OWNERSHIP_ARC_MUTEX,
    Forbid,
    "OWNERSHIP_ARC_MUTEX: avoid Arc<Mutex<T>> or Arc<RwLock<T>> shared mutable state; prefer single-owner channels or borrowing"
}

declare_lint! {
    pub OWNERSHIP_RC_REFCELL,
    Forbid,
    "OWNERSHIP_RC_REFCELL: avoid Rc<RefCell<T>> or Rc<Cell<T>> interior-mutability soup; model explicit ownership"
}

declare_lint! {
    pub OWNERSHIP_CLONE_IN_LOOP,
    Forbid,
    "OWNERSHIP_CLONE_IN_LOOP: borrow slices or consume values instead of duplicating them inside loops"
}

declare_lint! {
    pub OWNERSHIP_CLONE_ON_COPY,
    Forbid,
    "OWNERSHIP_CLONE_ON_COPY: redundant .clone() on a Copy type; copy by value instead"
}

declare_lint! {
    pub AI_LAZY_BOX_DYN_ERROR,
    Forbid,
    "AI_LAZY_BOX_DYN_ERROR: avoid type-erased Box<dyn Error>; return a typed domain error enum"
}

declare_lint! {
    pub AI_SILENT_RESULT_DROP,
    Forbid,
    "AI_SILENT_RESULT_DROP: do not silently discard a Result; handle or propagate the error"
}

declare_lint! {
    pub OWNERSHIP_TYPE_TOO_LARGE,
    Forbid,
    "OWNERSHIP_TYPE_TOO_LARGE: type has too many nested types for the bounded ownership walk; split it into smaller named types"
}

#[derive(Default)]
struct OwnershipSurface {
    loop_depth: usize,
}

impl_lint_pass!(OwnershipSurface => [
    OWNERSHIP_ARC_MUTEX,
    OWNERSHIP_RC_REFCELL,
    OWNERSHIP_CLONE_IN_LOOP,
    OWNERSHIP_CLONE_ON_COPY,
    OWNERSHIP_EXPLICIT_CLONE,
    OWNERSHIP_RESOURCE_LEAK,
    AI_LAZY_BOX_DYN_ERROR,
    AI_SILENT_RESULT_DROP,
    OWNERSHIP_TYPE_TOO_LARGE,
]);

pub(crate) fn register(lint_store: &mut LintStore) {
    lint_store.register_lints(&[
        OWNERSHIP_ARC_MUTEX,
        OWNERSHIP_RC_REFCELL,
        OWNERSHIP_CLONE_IN_LOOP,
        OWNERSHIP_CLONE_ON_COPY,
        OWNERSHIP_EXPLICIT_CLONE,
        OWNERSHIP_RESOURCE_LEAK,
        AI_LAZY_BOX_DYN_ERROR,
        AI_SILENT_RESULT_DROP,
        OWNERSHIP_TYPE_TOO_LARGE,
    ]);
    lint_store.register_late_pass(|_| Box::new(OwnershipSurface::default()));
}

impl<'tcx> LateLintPass<'tcx> for OwnershipSurface {
    fn check_item(&mut self, cx: &LateContext<'tcx>, item: &'tcx Item<'tcx>) {
        check_static_or_const(cx, item);
    }

    fn check_field_def(&mut self, cx: &LateContext<'tcx>, field: &'tcx FieldDef<'tcx>) {
        check_declared_type(cx, field.def_id, field.hir_id, field.span);
    }

    fn check_fn(
        &mut self,
        cx: &LateContext<'tcx>,
        _kind: FnKind<'tcx>,
        _decl: &'tcx FnDecl<'tcx>,
        _body: &'tcx rustc_hir::Body<'tcx>,
        span: Span,
        def_id: LocalDefId,
    ) {
        check_fn_signature_types(cx, def_id, span);
    }

    fn check_stmt(&mut self, cx: &LateContext<'tcx>, stmt: &'tcx Stmt<'tcx>) {
        check_stmt_ownership(cx, stmt);
    }

    fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx HirExpr<'tcx>) {
        self.loop_depth =
            self.loop_depth.saturating_add(usize::from(matches!(expr.kind, HirExprKind::Loop(..))));
        ownership_calls::check(cx, expr, self.loop_depth);
    }

    fn check_expr_post(&mut self, _cx: &LateContext<'tcx>, expr: &'tcx HirExpr<'tcx>) {
        self.loop_depth =
            self.loop_depth.saturating_sub(usize::from(matches!(expr.kind, HirExprKind::Loop(..))));
    }
}

fn check_static_or_const(cx: &LateContext<'_>, item: &Item<'_>) {
    if matches!(item.kind, ItemKind::Static(..) | ItemKind::Const(..)) {
        check_declared_type(cx, item.owner_id.def_id, item.hir_id(), item.span);
    }
}

fn check_stmt_ownership(cx: &LateContext<'_>, stmt: &Stmt<'_>) {
    if in_test_module(cx, stmt.hir_id) {
        return;
    }
    match stmt.kind {
        StmtKind::Let(local) => check_let_stmt(cx, local),
        StmtKind::Semi(expr) if is_core_result(cx, cx.typeck_results().expr_ty(expr)) => {
            emit_silent_result_drop(cx, expr.span.source_callsite());
        }
        _ => {}
    }
}

fn check_declared_type(cx: &LateContext<'_>, def_id: LocalDefId, hir_id: HirId, span: Span) {
    if !in_test_module(cx, hir_id) {
        let ty = cx.tcx.type_of(def_id).instantiate_identity().skip_normalization();
        check_disallowed_type(cx, ty, span);
    }
}

fn check_fn_signature_types(cx: &LateContext<'_>, def_id: LocalDefId, span: Span) {
    let is_named_fn = matches!(cx.tcx.def_kind(def_id), DefKind::Fn | DefKind::AssocFn);
    if !is_named_fn || in_test_module(cx, cx.tcx.local_def_id_to_hir_id(def_id)) {
        return;
    }
    let sig = cx.tcx.fn_sig(def_id).instantiate_identity().skip_binder();
    for input in sig.inputs() {
        check_disallowed_type(cx, *input, span);
    }
    check_disallowed_type(cx, sig.output(), span);
}

fn check_let_stmt(cx: &LateContext<'_>, local: &LetStmt<'_>) {
    let Some(init) = local.init else {
        return;
    };
    let Some(typeck) = cx.maybe_typeck_results() else {
        return;
    };
    check_disallowed_type(cx, typeck.expr_ty(init), local.span);
    if !matches!(local.source, LocalSource::AsyncFn) && discards_result(cx, typeck, local.pat) {
        emit_silent_result_drop(cx, local.span);
    }
}

fn discards_result<'tcx>(
    cx: &LateContext<'tcx>,
    typeck: &TypeckResults<'tcx>,
    pat: &Pat<'_>,
) -> bool {
    let mut found = false;
    pat.walk(|part| {
        found = found || (ignores_value(cx, part) && is_core_result(cx, typeck.pat_ty(part)));
        matches!(part.kind, PatKind::Tuple(..))
    });
    found
}

fn ignores_value(cx: &LateContext<'_>, pat: &Pat<'_>) -> bool {
    match pat.kind {
        PatKind::Wild => true,
        PatKind::Binding(_, _, ident, _) => {
            ident.as_str().starts_with('_') && !in_drop_impl(cx, pat.hir_id)
        }
        _ => false,
    }
}

fn in_drop_impl(cx: &LateContext<'_>, hir_id: HirId) -> bool {
    cx.tcx
        .trait_item_of(cx.tcx.hir_enclosing_body_owner(hir_id))
        .and_then(|method| cx.tcx.trait_of_assoc(method))
        .is_some_and(|parent| cx.tcx.lang_items().drop_trait() == Some(parent))
}

const MAX_TYPE_WALK_NODES: usize = 4096;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum DisallowedTypeHit {
    ArcMutex,
    RcRefCell,
    BoxDynError,
}

fn check_disallowed_type<'tcx>(cx: &LateContext<'tcx>, ty: Ty<'tcx>, span: Span) {
    let nodes = ty
        .walk()
        .filter_map(GenericArg::as_type)
        .take(MAX_TYPE_WALK_NODES.saturating_add(1))
        .collect::<Vec<_>>();
    let hits = nodes.iter().filter_map(|node| disallowed_type(cx, *node)).collect::<BTreeSet<_>>();
    for hit in hits {
        emit_disallowed_type(cx, hit, span);
    }
    if nodes.len() > MAX_TYPE_WALK_NODES {
        emit_type_too_large(cx, span);
    }
}

fn disallowed_type<'tcx>(cx: &LateContext<'tcx>, ty: Ty<'tcx>) -> Option<DisallowedTypeHit> {
    let TyKind::Adt(adt, args) = ty.kind() else {
        return None;
    };
    let path = cx.tcx.def_path_str(adt.did());
    if is_arc_path(&path) && first_type_arg_matches(cx, args, is_mutex_or_rwlock_path) {
        return Some(DisallowedTypeHit::ArcMutex);
    }
    if is_rc_path(&path) && first_type_arg_matches(cx, args, is_refcell_or_cell_path) {
        return Some(DisallowedTypeHit::RcRefCell);
    }
    (is_box_path(&path) && first_type_arg_is_dyn_error(cx, args))
        .then_some(DisallowedTypeHit::BoxDynError)
}

fn emit_disallowed_type(cx: &LateContext<'_>, hit: DisallowedTypeHit, span: Span) {
    match hit {
        DisallowedTypeHit::ArcMutex => emit_arc_mutex(cx, span),
        DisallowedTypeHit::RcRefCell => emit_rc_refcell(cx, span),
        DisallowedTypeHit::BoxDynError => emit_box_dyn_error(cx, span),
    }
}

fn first_type_arg_matches<'tcx>(
    cx: &LateContext<'tcx>,
    args: ty::GenericArgsRef<'tcx>,
    predicate: fn(&str) -> bool,
) -> bool {
    let Some(first) = args.types().next() else {
        return false;
    };
    let TyKind::Adt(inner_adt, _) = first.peel_refs().kind() else {
        return false;
    };
    predicate(&cx.tcx.def_path_str(inner_adt.did()))
}

fn first_type_arg_is_dyn_error<'tcx>(
    cx: &LateContext<'tcx>,
    args: ty::GenericArgsRef<'tcx>,
) -> bool {
    let Some(first) = args.types().next() else {
        return false;
    };
    let TyKind::Dynamic(preds, _) = first.kind() else {
        return false;
    };
    preds.principal_def_id().is_some_and(|did| is_error_trait_path(&cx.tcx.def_path_str(did)))
}

pub(crate) fn is_core_result<'tcx>(cx: &LateContext<'tcx>, ty: Ty<'tcx>) -> bool {
    let TyKind::Adt(adt, _) = ty.peel_refs().kind() else {
        return false;
    };
    matches!(
        cx.tcx.def_path_str(adt.did()).as_str(),
        "core::result::Result" | "std::result::Result"
    )
}

fn is_arc_path(path: &str) -> bool {
    matches!(path, "alloc::sync::Arc" | "std::sync::Arc")
}

fn is_rc_path(path: &str) -> bool {
    matches!(path, "alloc::rc::Rc" | "std::rc::Rc")
}

fn is_box_path(path: &str) -> bool {
    matches!(path, "alloc::boxed::Box" | "std::boxed::Box")
}

fn is_mutex_or_rwlock_path(path: &str) -> bool {
    path.ends_with("::Mutex") || path.ends_with("::RwLock")
}

fn is_refcell_or_cell_path(path: &str) -> bool {
    matches!(
        path,
        "core::cell::RefCell" | "std::cell::RefCell" | "core::cell::Cell" | "std::cell::Cell"
    )
}

fn is_error_trait_path(path: &str) -> bool {
    matches!(path, "core::error::Error" | "std::error::Error")
}

fn emit_arc_mutex(cx: &LateContext<'_>, span: Span) {
    cx.emit_span_lint(
        OWNERSHIP_ARC_MUTEX,
        span,
        DiagDecorator(|diag| {
            let _decorated = diag
                .primary_message(
                    "OWNERSHIP_ARC_MUTEX: shared mutable Arc<Mutex<T>> / Arc<RwLock<T>> is forbidden",
                )
                .help("prefer single-owner state, message passing, or explicit &mut borrowing");
        }),
    );
}

fn emit_rc_refcell(cx: &LateContext<'_>, span: Span) {
    cx.emit_span_lint(
        OWNERSHIP_RC_REFCELL,
        span,
        DiagDecorator(|diag| {
            let _decorated = diag
                .primary_message(
                    "OWNERSHIP_RC_REFCELL: shared interior-mutable Rc<RefCell<T>> / Rc<Cell<T>> is forbidden",
                )
                .help("model explicit ownership or pass &mut references through call boundaries");
        }),
    );
}

pub(crate) fn emit_clone_in_loop(cx: &LateContext<'_>, span: Span) {
    cx.emit_span_lint(
        OWNERSHIP_CLONE_IN_LOOP,
        span,
        DiagDecorator(|diag| {
            let _decorated = diag
                .primary_message("OWNERSHIP_CLONE_IN_LOOP: avoid duplicating values inside a loop")
                .help("borrow slices or transfer ownership to the consumer");
        }),
    );
}

pub(crate) fn emit_clone_on_copy(cx: &LateContext<'_>, span: Span) {
    cx.emit_span_lint(
        OWNERSHIP_CLONE_ON_COPY,
        span,
        DiagDecorator(|diag| {
            let _decorated = diag
                .primary_message("OWNERSHIP_CLONE_ON_COPY: redundant .clone() on a Copy type")
                .help("copy the value directly instead of calling .clone()");
        }),
    );
}

fn emit_box_dyn_error(cx: &LateContext<'_>, span: Span) {
    cx.emit_span_lint(
        AI_LAZY_BOX_DYN_ERROR,
        span,
        DiagDecorator(|diag| {
            let _decorated = diag
                .primary_message(
                    "AI_LAZY_BOX_DYN_ERROR: type-erased Box<dyn Error> is forbidden in domain signatures",
                )
                .help("define a concrete typed error enum (e.g., via thiserror)");
        }),
    );
}

fn emit_type_too_large(cx: &LateContext<'_>, span: Span) {
    cx.emit_span_lint(
        OWNERSHIP_TYPE_TOO_LARGE,
        span,
        DiagDecorator(|diag| {
            let _decorated = diag
                .primary_message(format!(
                    "OWNERSHIP_TYPE_TOO_LARGE: type too large to analyse; the ownership walk stopped after {MAX_TYPE_WALK_NODES} type nodes with nested types left unchecked"
                ))
                .help("split the type into smaller named types so every nested type can be checked");
        }),
    );
}

pub(crate) fn emit_silent_result_drop(cx: &LateContext<'_>, span: Span) {
    cx.emit_span_lint(
        AI_SILENT_RESULT_DROP,
        span,
        DiagDecorator(|diag| {
            let _decorated = diag
                .primary_message("AI_SILENT_RESULT_DROP: silently discarding a Result is forbidden")
                .help("propagate the error with `?` or match it explicitly");
        }),
    );
}
