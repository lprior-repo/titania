use std::{collections::HashSet, ops::ControlFlow};

use rustc_errors::DiagDecorator;
use rustc_hir::{
    Expr as HirExpr, ExprKind as HirExprKind, FieldDef, FnDecl, Item, ItemKind, LetStmt, PatKind,
    Stmt, StmtKind, def::DefKind, intravisit::FnKind,
};
use rustc_lint::{LateContext, LateLintPass, LintContext, LintStore};
use rustc_middle::ty::{self, Ty, TyKind};
use rustc_session::{declare_lint, impl_lint_pass};
use rustc_span::{Span, def_id::LocalDefId, sym};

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
    "OWNERSHIP_CLONE_IN_LOOP: avoid heap cloning inside loops; borrow slices or hoist allocations outside the loop"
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
    "AI_SILENT_RESULT_DROP: do not silently discard a Result with `let _ = ...`; handle or propagate the error"
}

declare_lint! {
    pub OWNERSHIP_TYPE_TOO_LARGE,
    Forbid,
    "OWNERSHIP_TYPE_TOO_LARGE: type has too many nested types for the bounded ownership walk; split it into smaller named types"
}

#[derive(Default)]
struct OwnershipSurface {
    test_module_depth: usize,
    loop_depth: usize,
}

impl_lint_pass!(OwnershipSurface => [
    OWNERSHIP_ARC_MUTEX,
    OWNERSHIP_RC_REFCELL,
    OWNERSHIP_CLONE_IN_LOOP,
    OWNERSHIP_CLONE_ON_COPY,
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
        AI_LAZY_BOX_DYN_ERROR,
        AI_SILENT_RESULT_DROP,
        OWNERSHIP_TYPE_TOO_LARGE,
    ]);
    lint_store.register_late_pass(|_| Box::new(OwnershipSurface::default()));
}

impl<'tcx> LateLintPass<'tcx> for OwnershipSurface {
    fn check_item(&mut self, cx: &LateContext<'tcx>, item: &'tcx Item<'tcx>) {
        self.test_module_depth =
            self.test_module_depth.saturating_add(usize::from(is_cfg_test_mod(cx, item)));
    }

    fn check_item_post(&mut self, cx: &LateContext<'tcx>, item: &'tcx Item<'tcx>) {
        self.test_module_depth =
            self.test_module_depth.saturating_sub(usize::from(is_cfg_test_mod(cx, item)));
    }

    fn check_field_def(&mut self, cx: &LateContext<'tcx>, field: &'tcx FieldDef<'tcx>) {
        let _emitted =
            outside_test_module(self.test_module_depth).then(|| check_field_type(cx, field));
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
        let _emitted = outside_test_module(self.test_module_depth)
            .then(|| check_fn_signature_types(cx, def_id, span));
    }

    fn check_stmt(&mut self, cx: &LateContext<'tcx>, stmt: &'tcx Stmt<'tcx>) {
        let _emitted =
            outside_test_module(self.test_module_depth).then(|| check_stmt_ownership(cx, stmt));
    }

    fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx HirExpr<'tcx>) {
        self.loop_depth =
            self.loop_depth.saturating_add(usize::from(matches!(expr.kind, HirExprKind::Loop(..))));
        let depth = self.loop_depth;
        let _emitted = outside_test_module(self.test_module_depth)
            .then(|| check_expr_ownership(cx, expr, depth));
    }

    fn check_expr_post(&mut self, _cx: &LateContext<'tcx>, expr: &'tcx HirExpr<'tcx>) {
        self.loop_depth =
            self.loop_depth.saturating_sub(usize::from(matches!(expr.kind, HirExprKind::Loop(..))));
    }
}

const fn outside_test_module(depth: usize) -> bool {
    depth == 0
}

fn check_field_type<'tcx>(cx: &LateContext<'tcx>, field: &'tcx FieldDef<'tcx>) {
    let ty = cx.tcx.type_of(field.def_id).instantiate_identity().skip_normalization();
    check_disallowed_type(cx, ty, field.span);
}

fn check_stmt_ownership<'tcx>(cx: &LateContext<'tcx>, stmt: &'tcx Stmt<'tcx>) {
    if let StmtKind::Let(local) = stmt.kind {
        check_let_stmt(cx, local);
    }
}

fn is_cfg_test_mod(cx: &LateContext<'_>, item: &Item<'_>) -> bool {
    if !matches!(item.kind, ItemKind::Mod(..)) {
        return false;
    }
    cx.tcx.hir_attrs(item.hir_id()).iter().any(is_cfg_test_hir_attr)
}

fn is_cfg_test_hir_attr(attr: &rustc_hir::Attribute) -> bool {
    attr.has_name(sym::cfg)
        && attr.meta_item_list().into_iter().flatten().any(|inner| inner.has_name(sym::test))
}

fn check_fn_signature_types(cx: &LateContext<'_>, def_id: LocalDefId, span: Span) {
    if !matches!(cx.tcx.def_kind(def_id), DefKind::Fn | DefKind::AssocFn) {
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
    let init_ty = typeck.expr_ty(init);
    check_disallowed_type(cx, init_ty, local.span);
    if matches!(local.pat.kind, PatKind::Wild) && is_core_result(cx, init_ty) {
        emit_silent_result_drop(cx, local.span);
    }
}

fn check_expr_ownership(cx: &LateContext<'_>, expr: &HirExpr<'_>, loop_depth: usize) {
    let HirExprKind::MethodCall(seg, receiver, _, _) = &expr.kind else {
        return;
    };
    let name = seg.ident.name.as_str();
    if !matches!(name, "clone" | "to_owned") {
        return;
    }
    let Some(typeck) = cx.maybe_typeck_results() else {
        return;
    };
    let recv_ty = typeck.expr_ty(receiver).peel_refs();
    if name == "clone" && cx.tcx.type_is_copy_modulo_regions(cx.typing_env(), recv_ty) {
        emit_clone_on_copy(cx, seg.ident.span);
        return;
    }
    if loop_depth > 0 {
        emit_clone_in_loop(cx, seg.ident.span);
    }
}

const MAX_TYPE_WALK_NODES: usize = 4096;

#[derive(Clone, Copy)]
enum DisallowedTypeHit {
    ArcMutex,
    RcRefCell,
    BoxDynError,
}

enum TypeVisit<'tcx> {
    Hit(DisallowedTypeHit),
    Descend(Vec<Ty<'tcx>>),
}

enum TypeWalkOutcome {
    Complete(Vec<DisallowedTypeHit>),
    Exhausted(Vec<DisallowedTypeHit>),
}

struct TypeWalk<'tcx> {
    pending: Vec<Ty<'tcx>>,
    visited: HashSet<Ty<'tcx>>,
    hits: Vec<DisallowedTypeHit>,
}

impl<'tcx> TypeWalk<'tcx> {
    fn start(ty: Ty<'tcx>) -> Self {
        Self { pending: vec![ty], visited: HashSet::new(), hits: Vec::new() }
    }

    fn has_unvisited_work(&self) -> bool {
        self.pending.iter().any(|ty| !self.visited.contains(ty))
    }
}

fn finish_type_walk(walk: TypeWalk<'_>) -> TypeWalkOutcome {
    if walk.has_unvisited_work() {
        return TypeWalkOutcome::Exhausted(walk.hits);
    }
    TypeWalkOutcome::Complete(walk.hits)
}

fn check_disallowed_type<'tcx>(cx: &LateContext<'tcx>, ty: Ty<'tcx>, span: Span) {
    match disallowed_type_hits(cx, ty) {
        TypeWalkOutcome::Complete(hits) => emit_disallowed_types(cx, hits, span),
        TypeWalkOutcome::Exhausted(hits) => {
            emit_disallowed_types(cx, hits, span);
            emit_type_too_large(cx, span);
        }
    }
}

fn emit_disallowed_types(cx: &LateContext<'_>, hits: Vec<DisallowedTypeHit>, span: Span) {
    for hit in hits {
        emit_disallowed_type(cx, hit, span);
    }
}

fn disallowed_type_hits<'tcx>(cx: &LateContext<'tcx>, ty: Ty<'tcx>) -> TypeWalkOutcome {
    let walk = (0..MAX_TYPE_WALK_NODES)
        .try_fold(TypeWalk::start(ty), |state, _| walk_type_step(cx, state));
    match walk {
        ControlFlow::Break(hits) => TypeWalkOutcome::Complete(hits),
        ControlFlow::Continue(state) => finish_type_walk(state),
    }
}

fn walk_type_step<'tcx>(
    cx: &LateContext<'tcx>,
    mut walk: TypeWalk<'tcx>,
) -> ControlFlow<Vec<DisallowedTypeHit>, TypeWalk<'tcx>> {
    let Some(current) = walk.pending.pop() else {
        return ControlFlow::Break(walk.hits);
    };
    if !walk.visited.insert(current) {
        return ControlFlow::Continue(walk);
    }
    match visit_type(cx, current) {
        TypeVisit::Hit(hit) => walk.hits.push(hit),
        TypeVisit::Descend(children) => {
            let visited = &walk.visited;
            walk.pending
                .extend(children.into_iter().rev().filter(|child| !visited.contains(child)));
        }
    }
    ControlFlow::Continue(walk)
}

fn visit_type<'tcx>(cx: &LateContext<'tcx>, ty: Ty<'tcx>) -> TypeVisit<'tcx> {
    let peeled = ty.peel_refs();
    let TyKind::Adt(adt, args) = peeled.kind() else {
        return TypeVisit::Descend(Vec::new());
    };
    let path = cx.tcx.def_path_str(adt.did());
    if is_arc_path(&path) && first_type_arg_matches(cx, args, is_mutex_or_rwlock_path) {
        return TypeVisit::Hit(DisallowedTypeHit::ArcMutex);
    }
    if is_rc_path(&path) && first_type_arg_matches(cx, args, is_refcell_or_cell_path) {
        return TypeVisit::Hit(DisallowedTypeHit::RcRefCell);
    }
    if is_box_path(&path) && first_type_arg_is_dyn_error(cx, args) {
        return TypeVisit::Hit(DisallowedTypeHit::BoxDynError);
    }
    TypeVisit::Descend(args.types().collect())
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

fn is_core_result<'tcx>(cx: &LateContext<'tcx>, ty: Ty<'tcx>) -> bool {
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

fn emit_clone_in_loop(cx: &LateContext<'_>, span: Span) {
    cx.emit_span_lint(
        OWNERSHIP_CLONE_IN_LOOP,
        span,
        DiagDecorator(|diag| {
            let _decorated = diag
                .primary_message(
                    "OWNERSHIP_CLONE_IN_LOOP: avoid .clone() / .to_owned() inside a loop",
                )
                .help("borrow slices/references inside the loop or hoist ownership outside");
        }),
    );
}

fn emit_clone_on_copy(cx: &LateContext<'_>, span: Span) {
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

fn emit_silent_result_drop(cx: &LateContext<'_>, span: Span) {
    cx.emit_span_lint(
        AI_SILENT_RESULT_DROP,
        span,
        DiagDecorator(|diag| {
            let _decorated = diag
                .primary_message(
                    "AI_SILENT_RESULT_DROP: silently discarding a Result with `let _ = ...` is forbidden",
                )
                .help("propagate the error with `?` or match it explicitly");
        }),
    );
}
