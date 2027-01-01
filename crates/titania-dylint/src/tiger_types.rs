use rustc_errors::DiagDecorator;
use rustc_hir::{FieldDef, def::DefKind};
use rustc_lint::{LateContext, LateLintPass, LintContext, LintStore};
use rustc_middle::ty::{self, IntTy, Ty, UintTy};
use rustc_session::{declare_lint, impl_lint_pass};

use crate::{test_scope::in_test_module, tigerstyle_surface::is_core_span};

declare_lint! {
    pub TIGERSTYLE_NATIVE_WIDTH_FIELD,
    Deny,
    "TIGERSTYLE_NATIVE_WIDTH_FIELD: use fixed-width integers in core data fields"
}

struct TigerTypes;

impl_lint_pass!(TigerTypes => [TIGERSTYLE_NATIVE_WIDTH_FIELD]);

pub(crate) fn register(store: &mut LintStore) {
    store.register_lints(&[TIGERSTYLE_NATIVE_WIDTH_FIELD]);
    store.register_late_pass(|_| Box::new(TigerTypes));
}

impl<'tcx> LateLintPass<'tcx> for TigerTypes {
    fn check_field_def(&mut self, cx: &LateContext<'tcx>, field: &'tcx FieldDef<'tcx>) {
        let site = field.ty.span.source_callsite();
        if !is_core_span(cx, site) || in_test_module(cx, field.hir_id) {
            return;
        }
        let parent = cx.tcx.parent(field.def_id.to_def_id());
        if !matches!(cx.tcx.def_kind(parent), DefKind::Struct | DefKind::Variant) {
            return;
        }
        let resolved = cx.tcx.type_of(field.def_id).instantiate_identity().skip_normalization();
        if contains_native_width(resolved) {
            cx.emit_span_lint(
                TIGERSTYLE_NATIVE_WIDTH_FIELD,
                site,
                DiagDecorator(|diag| {
                    let _diagnostic = diag
                        .primary_message(
                            "TIGERSTYLE_NATIVE_WIDTH_FIELD: core field contains `usize` or `isize`",
                        )
                        .help("store a fixed-width integer and convert at the indexing boundary");
                }),
            );
        }
    }
}

fn contains_native_width(resolved: Ty<'_>) -> bool {
    let mut parts = resolved.walk();
    while let Some(part) = parts.next() {
        match part.as_type().map(Ty::kind) {
            Some(ty::Uint(UintTy::Usize) | ty::Int(IntTy::Isize)) => return true,
            Some(ty::Adt(def, _)) if def.is_phantom_data() => parts.skip_current_subtree(),
            None => parts.skip_current_subtree(),
            _ => {}
        }
    }
    false
}
