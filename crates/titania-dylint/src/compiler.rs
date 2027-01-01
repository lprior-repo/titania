use rustc_lint::{EarlyLintPass, LateContext, LateLintPass, LintStore};
use rustc_middle::ty::TypeckResults;

#[rustversion::since(2026-08-20)]
pub(crate) fn early<P: EarlyLintPass + 'static>(store: &mut LintStore, make: fn() -> P) {
    store.register_early_lint_pass(Box::new(move || Box::new(make())));
}

#[rustversion::before(2026-08-20)]
pub(crate) fn early<P: EarlyLintPass + 'static>(store: &mut LintStore, make: fn() -> P) {
    store.register_early_pass(move || Box::new(make()));
}

#[rustversion::since(2026-08-20)]
pub(crate) fn pre_expansion<P: EarlyLintPass + 'static>(store: &mut LintStore, make: fn() -> P) {
    store.register_pre_expansion_lint_pass(Box::new(move || Box::new(make())));
}

#[rustversion::before(2026-08-20)]
pub(crate) fn pre_expansion<P: EarlyLintPass + 'static>(store: &mut LintStore, make: fn() -> P) {
    store.register_pre_expansion_pass(move || Box::new(make()));
}

#[rustversion::since(2026-08-20)]
pub(crate) fn late<P: for<'tcx> LateLintPass<'tcx> + 'static>(
    store: &mut LintStore,
    make: fn() -> P,
) {
    store.register_late_lint_pass(Box::new(move |_| Box::new(make())));
}

#[rustversion::before(2026-08-20)]
pub(crate) fn late<P: for<'tcx> LateLintPass<'tcx> + 'static>(
    store: &mut LintStore,
    make: fn() -> P,
) {
    store.register_late_pass(move |_| Box::new(make()));
}

#[rustversion::since(2026-08-20)]
pub(crate) const fn typeck<'tcx>(cx: &LateContext<'tcx>) -> Option<&'tcx TypeckResults<'tcx>> {
    cx.typeck_results
}

#[rustversion::before(2026-08-20)]
pub(crate) fn typeck<'tcx>(cx: &LateContext<'tcx>) -> Option<&'tcx TypeckResults<'tcx>> {
    cx.maybe_typeck_results()
}

#[rustversion::since(2026-08-20)]
pub(crate) fn const_body(value: &rustc_ast::ConstItem) -> Option<&rustc_ast::Expr> {
    value.body.as_deref()
}

#[rustversion::before(2026-08-20)]
pub(crate) fn const_body(value: &rustc_ast::ConstItem) -> Option<&rustc_ast::Expr> {
    value.rhs_kind.expr()
}

#[rustversion::since(2026-08-20)]
pub(crate) fn for_iterator(kind: &rustc_ast::ExprKind) -> Option<&rustc_ast::Expr> {
    let rustc_ast::ExprKind::ForLoop(loop_expr) = kind else { return None };
    Some(&loop_expr.iter)
}

#[rustversion::before(2026-08-20)]
pub(crate) fn for_iterator(kind: &rustc_ast::ExprKind) -> Option<&rustc_ast::Expr> {
    let rustc_ast::ExprKind::ForLoop { iter, .. } = kind else { return None };
    Some(iter)
}

#[rustversion::since(2026-08-20)]
pub(crate) fn first_type(ty: rustc_middle::ty::Ty<'_>) -> Option<rustc_middle::ty::Ty<'_>> {
    let rustc_middle::ty::TyKind::FnDef(_, args) = ty.kind() else { return None };
    args.skip_binder().types().next()
}

#[rustversion::before(2026-08-20)]
pub(crate) fn first_type(ty: rustc_middle::ty::Ty<'_>) -> Option<rustc_middle::ty::Ty<'_>> {
    let rustc_middle::ty::TyKind::FnDef(_, args) = ty.kind() else { return None };
    args.types().next()
}
