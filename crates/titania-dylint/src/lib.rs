#![feature(rustc_private)]

#[rustversion::since(2026-08-20)]
extern crate rustc_attr_ir;
#[rustversion::since(2026-08-20)]
extern crate rustc_crate_store;

extern crate rustc_ast;
extern crate rustc_ast_pretty;
extern crate rustc_driver as _;
extern crate rustc_errors;
extern crate rustc_hir;
extern crate rustc_lint;
extern crate rustc_middle;
extern crate rustc_session;
extern crate rustc_span;

pub mod compiler;
pub mod deterministic_core;
pub mod functional_surface;
pub mod ownership_calls;
pub mod ownership_surface;
pub mod panic_surface;
pub mod test_scope;
pub mod tiger_alloc;
pub mod tiger_asserts;
pub mod tiger_bounds;
pub mod tiger_defaults;
pub mod tiger_recursion;
pub mod tiger_resources;
pub mod tiger_types;
pub mod tigerstyle_surface;

use rustc_ast::{AttrStyle, MetaItem, MetaItemInner};
#[rustversion::since(2026-08-20)]
use rustc_crate_store::CrateSource;
use rustc_errors::DiagDecorator;
use rustc_hir::{
    FieldDef, HirId, ImplItem, Item, TraitItem, Variant,
    def_id::{CrateNum, LocalDefId},
};
use rustc_lint::{EarlyContext, EarlyLintPass, LateContext, LateLintPass, LintContext, LintStore};
use rustc_middle::ty::TyCtxt;
#[rustversion::before(2026-08-20)]
use rustc_session::cstore::CrateSource;
use rustc_session::{declare_lint, impl_lint_pass};
use rustc_span::{Span, sym};

use std::path::{Path, PathBuf};

#[expect(
    unsafe_code,
    reason = "Dylint requires an unsafe no_mangle ABI export for version discovery"
)]
#[unsafe(no_mangle)]
pub extern "C" fn dylint_version() -> *mut std::os::raw::c_char {
    std::ffi::CString::new(dylint_linting::DYLINT_VERSION)
        .map_or(std::ptr::null_mut(), std::ffi::CString::into_raw)
}

declare_lint! {
    pub BYPASS_PUB_ALLOW,
    Forbid,
    "BYPASS_PUB_ALLOW: public API item weakens lint policy with an allow attribute"
}

declare_lint! {
    pub BYPASS_ATTR_CONTEXT,
    Forbid,
    "BYPASS_ATTR_CONTEXT: public allow attribute comes from expanded code"
}

declare_lint! {
    pub BYPASS_REQUIRED_LINT_WEAKENING,
    Forbid,
    "BYPASS_REQUIRED_LINT_WEAKENING: attribute weakens mandatory Titania lint policy"
}

declare_lint! {
    pub BYPASS_INTERNAL_UNSTABLE,
    Forbid,
    "BYPASS_INTERNAL_UNSTABLE: macro permits unstable internals through expansion"
}

declare_lint! {
    pub BYPASS_INTERNAL_UNSAFE,
    Forbid,
    "BYPASS_INTERNAL_UNSAFE: macro permits unsafe internals through expansion"
}

struct PubAllow;

impl_lint_pass!(PubAllow => [BYPASS_PUB_ALLOW, BYPASS_ATTR_CONTEXT]);

impl<'tcx> LateLintPass<'tcx> for PubAllow {
    fn check_item(&mut self, cx: &LateContext<'tcx>, item: &'tcx Item<'tcx>) {
        check_public_allow(cx, item.owner_id.def_id, item.hir_id(), item.span);
    }

    fn check_impl_item(&mut self, cx: &LateContext<'tcx>, item: &'tcx ImplItem<'tcx>) {
        check_public_allow(cx, item.owner_id.def_id, item.hir_id(), item.span);
    }

    fn check_trait_item(&mut self, cx: &LateContext<'tcx>, item: &'tcx TraitItem<'tcx>) {
        check_public_allow(cx, item.owner_id.def_id, item.hir_id(), item.span);
    }

    fn check_field_def(&mut self, cx: &LateContext<'tcx>, field: &'tcx FieldDef<'tcx>) {
        check_public_allow(cx, field.def_id, field.hir_id, field.span);
    }

    fn check_variant(&mut self, cx: &LateContext<'tcx>, variant: &'tcx Variant<'tcx>) {
        check_public_allow(cx, variant.def_id, variant.hir_id, variant.span);
    }
}

fn check_public_allow(cx: &LateContext<'_>, def_id: LocalDefId, hir_id: HirId, item_span: Span) {
    if !cx.tcx.local_visibility(def_id).is_public() {
        return;
    }
    cx.tcx.hir_attrs(hir_id).iter().filter(|attr| attr.has_name(sym::allow)).for_each(|attr| {
        emit_pub_allow_attr(cx, item_span, attr.span());
    });
}

struct RequiredLintWeakening;

impl_lint_pass!(RequiredLintWeakening => [BYPASS_REQUIRED_LINT_WEAKENING]);

impl EarlyLintPass for RequiredLintWeakening {
    fn check_attribute(&mut self, cx: &EarlyContext<'_>, attr: &rustc_ast::Attribute) {
        lint_args(attr)
            .filter(|lint| is_weakening_attr(attr, lint) && is_required_lint(lint))
            .for_each(|lint| emit_required_lint_weakening(cx, attr.span, &lint));
    }
}

fn is_weakening_attr(attr: &rustc_ast::Attribute, lint: &str) -> bool {
    let lowers = attr.has_name(sym::allow) || attr.has_name(sym::warn);
    if lint.starts_with("tigerstyle_") {
        return lowers || attr.has_name(sym::expect);
    }
    match attr.style {
        AttrStyle::Inner => lowers || attr.has_name(sym::expect),
        AttrStyle::Outer => lowers && !attr.span.from_expansion(),
    }
}

struct InternalEscape;

impl_lint_pass!(InternalEscape => [BYPASS_INTERNAL_UNSTABLE, BYPASS_INTERNAL_UNSAFE]);

impl EarlyLintPass for InternalEscape {
    fn check_attribute(&mut self, cx: &EarlyContext<'_>, attr: &rustc_ast::Attribute) {
        emit_internal_escapes(cx, attr);
    }
}

#[expect(
    clippy::no_mangle_with_rust_abi,
    reason = "Dylint's documented register_lints ABI is a Rust function with no_mangle"
)]
#[expect(
    unsafe_code,
    reason = "Dylint requires an unsafe no_mangle ABI export for lint registration"
)]
#[unsafe(no_mangle)]
pub fn register_lints(sess: &rustc_session::Session, lint_store: &mut LintStore) {
    dylint_linting::init_config(sess);
    lint_store.register_lints(&[
        BYPASS_PUB_ALLOW,
        BYPASS_ATTR_CONTEXT,
        BYPASS_REQUIRED_LINT_WEAKENING,
        BYPASS_INTERNAL_UNSTABLE,
        BYPASS_INTERNAL_UNSAFE,
    ]);
    deterministic_core::register(lint_store);
    functional_surface::register(lint_store);
    ownership_surface::register(lint_store);
    panic_surface::register(lint_store);
    tigerstyle_surface::register(lint_store);
    tiger_alloc::register(lint_store);
    tiger_asserts::register(lint_store);
    tiger_bounds::register(lint_store);
    tiger_defaults::register(lint_store);
    tiger_recursion::register(lint_store);
    tiger_resources::register(lint_store);
    tiger_types::register(lint_store);
    crate::compiler::early(lint_store, || RequiredLintWeakening);
    crate::compiler::early(lint_store, || InternalEscape);
    crate::compiler::late(lint_store, || PubAllow);
}

fn emit_pub_allow_attr(cx: &LateContext<'_>, item_span: Span, span: Span) {
    if is_compiler_lint_scaffolding(cx, span) {
        return;
    }
    if is_external_derive_generated(item_span, span) {
        return;
    }
    if span.from_expansion() {
        emit_attr_context(cx, span.source_callsite());
    } else {
        emit_pub_allow(cx, span);
    }
}

fn is_external_derive_generated(item_span: Span, attr_span: Span) -> bool {
    let generated = item_span.from_expansion() && attr_span.from_expansion();
    generated && shares_external_derive(item_span, attr_span)
}

fn shares_external_derive(item_span: Span, attr_span: Span) -> bool {
    let item_expn = item_span.ctxt().outer_expn_data();
    let attr_expn = attr_span.ctxt().outer_expn_data();
    let derive = is_derive_expn(&item_expn.kind) && is_derive_expn(&attr_expn.kind);
    let shared = item_expn
        .macro_def_id
        .zip(attr_expn.macro_def_id)
        .is_some_and(|(item_def, attr_def)| item_def == attr_def && !item_def.is_local());
    derive && shared
}

const fn is_derive_expn(kind: &rustc_span::hygiene::ExpnKind) -> bool {
    matches!(kind, rustc_span::hygiene::ExpnKind::Macro(rustc_span::hygiene::MacroKind::Derive, _))
}

fn is_compiler_lint_scaffolding(cx: &LateContext<'_>, span: Span) -> bool {
    let expn = span.ctxt().outer_expn_data();
    expn.macro_def_id.is_some_and(|def_id| {
        let path = cx.tcx.def_path_str(def_id);
        let scaffolding_path = matches!(
            path.as_str(),
            "rustc_session::declare_lint" | "rustc_session::impl_lint_pass"
        );
        scaffolding_path && is_crate_loaded_with_core(cx.tcx, def_id.krate)
    })
}

fn is_crate_loaded_with_core(tcx: TyCtxt<'_>, krate: CrateNum) -> bool {
    let Some(core_dir) = core_library_dir(tcx) else {
        return false;
    };
    crate_source_paths(tcx.used_crate_source(krate))
        .any(|path| path.parent() == Some(core_dir.as_path()))
}

fn core_library_dir(tcx: TyCtxt<'_>) -> Option<PathBuf> {
    let core = tcx.crates(()).iter().find(|&&cnum| tcx.crate_name(cnum).as_str() == "core")?;
    crate_source_paths(tcx.used_crate_source(*core))
        .find_map(|path| path.parent().map(Path::to_path_buf))
}

fn crate_source_paths(source: &CrateSource) -> impl Iterator<Item = &Path> {
    [source.rmeta.as_deref(), source.rlib.as_deref(), source.dylib.as_deref()].into_iter().flatten()
}

fn emit_pub_allow(cx: &LateContext<'_>, span: Span) {
    cx.emit_span_lint(
        BYPASS_PUB_ALLOW,
        span,
        DiagDecorator(|diag| {
            let _decorated = diag
                .primary_message(
                    "BYPASS_PUB_ALLOW: public API item weakens lint policy with #[allow(...)]",
                )
                .help("move any justified lint exception to the policy exceptions ledger");
        }),
    );
}

fn emit_attr_context(cx: &LateContext<'_>, span: Span) {
    cx.emit_span_lint(
        BYPASS_ATTR_CONTEXT,
        span,
        DiagDecorator(|diag| {
            let _decorated = diag
                .primary_message(
                    "BYPASS_ATTR_CONTEXT: public #[allow(...)] comes from macro expansion",
                )
                .help("write lint exceptions directly in reviewed source or ledger them");
        }),
    );
}

fn emit_required_lint_weakening(cx: &EarlyContext<'_>, span: Span, lint: &str) {
    cx.emit_span_lint(
        BYPASS_REQUIRED_LINT_WEAKENING,
        span,
        DiagDecorator(|diag| {
            let _decorated = diag
                .primary_message(format!(
                    "BYPASS_REQUIRED_LINT_WEAKENING: attribute weakens required lint `{lint}`"
                ))
                .help("keep the lint at deny/forbid level or use the audited exceptions ledger");
        }),
    );
}

fn emit_internal_unstable(cx: &EarlyContext<'_>, span: Span) {
    cx.emit_span_lint(
        BYPASS_INTERNAL_UNSTABLE,
        span,
        DiagDecorator(|diag| {
            let _decorated = diag
                .primary_message(
                    "BYPASS_INTERNAL_UNSTABLE: macro uses #[allow_internal_unstable(...)]",
                )
                .help("remove compiler-internal unstable escape hatches from macros");
        }),
    );
}

fn emit_internal_unsafe(cx: &EarlyContext<'_>, span: Span) {
    cx.emit_span_lint(
        BYPASS_INTERNAL_UNSAFE,
        span,
        DiagDecorator(|diag| {
            let _decorated = diag
                .primary_message("BYPASS_INTERNAL_UNSAFE: macro uses #[allow_internal_unsafe]")
                .help("remove compiler-internal unsafe escape hatches from macros");
        }),
    );
}

fn emit_internal_escapes(cx: &EarlyContext<'_>, attr: &rustc_ast::Attribute) {
    if attr.has_name(sym::allow_internal_unstable) {
        emit_internal_unstable(cx, attr.span);
    }
    if attr.has_name(sym::allow_internal_unsafe) {
        emit_internal_unsafe(cx, attr.span);
    }
}

fn lint_args(attr: &rustc_ast::Attribute) -> impl Iterator<Item = String> + '_ {
    attr.meta_item_list().into_iter().flatten().filter_map(lint_arg)
}

fn lint_arg(inner: MetaItemInner) -> Option<String> {
    match inner {
        MetaItemInner::MetaItem(meta) => Some(lint_path(&meta)),
        MetaItemInner::Lit(_) => None,
    }
}

fn lint_path(meta: &MetaItem) -> String {
    meta.path
        .segments
        .iter()
        .map(|segment| segment.ident.as_str().to_string())
        .collect::<Vec<_>>()
        .join("::")
}

fn is_required_lint(lint: &str) -> bool {
    REQUIRED_LINTS.contains(&lint)
}

const REQUIRED_LINTS: &[&str] = &[
    "warnings",
    "future_incompatible",
    "rust_2018_idioms",
    "unexpected_cfgs",
    "unsafe_code",
    "unsafe_op_in_unsafe_fn",
    "unused",
    "unused_must_use",
    "unused_results",
    "unreachable_pub",
    "let_underscore_drop",
    "elided_lifetimes_in_paths",
    "explicit_outlives_requirements",
    "trivial_casts",
    "trivial_numeric_casts",
    "variant_size_differences",
    "unused_extern_crates",
    "unused_import_braces",
    "keyword_idents_2024",
    "rustdoc::bare_urls",
    "clippy::all",
    "clippy::cargo",
    "clippy::pedantic",
    "clippy::restriction",
    "clippy::nursery",
    "clippy::correctness",
    "clippy::style",
    "clippy::suspicious",
    "clippy::complexity",
    "clippy::perf",
    "clippy::allow_attributes",
    "clippy::allow_attributes_without_reason",
    "clippy::unwrap_used",
    "clippy::expect_used",
    "clippy::unwrap_in_result",
    "clippy::let_underscore_must_use",
    "clippy::panic",
    "clippy::panic_in_result_fn",
    "clippy::todo",
    "clippy::unimplemented",
    "clippy::unreachable",
    "clippy::dbg_macro",
    "clippy::print_stdout",
    "clippy::print_stderr",
    "clippy::indexing_slicing",
    "clippy::string_slice",
    "clippy::get_unwrap",
    "clippy::arithmetic_side_effects",
    "clippy::as_conversions",
    "clippy::cast_possible_truncation",
    "clippy::cast_possible_wrap",
    "clippy::cast_sign_loss",
    "clippy::cast_precision_loss",
    "clippy::integer_division",
    "clippy::integer_division_remainder_used",
    "clippy::modulo_arithmetic",
    "clippy::float_arithmetic",
    "clippy::result_large_err",
    "clippy::result_unit_err",
    "clippy::map_err_ignore",
    "clippy::large_enum_variant",
    "clippy::cognitive_complexity",
    "clippy::too_many_arguments",
    "clippy::too_many_lines",
    "clippy::type_complexity",
    "clippy::excessive_nesting",
    "clippy::await_holding_lock",
    "clippy::await_holding_refcell_ref",
    "clippy::future_not_send",
    "clippy::large_futures",
    "clippy::disallowed_methods",
    "clippy::disallowed_macros",
    "clippy::disallowed_types",
    "clippy::disallowed_fields",
    "clippy::multiple_crate_versions",
    "clippy::wildcard_dependencies",
    "clippy::negative_feature_names",
    "clippy::redundant_feature_names",
    "ownership_arc_mutex",
    "ownership_rc_refcell",
    "ownership_clone_in_loop",
    "ownership_clone_on_copy",
    "ownership_explicit_clone",
    "ownership_resource_leak",
    "func_unwrap_used",
    "func_expect_used",
    "func_unwrap_or",
    "func_result_ok",
    "ai_lazy_box_dyn_error",
    "ai_silent_result_drop",
    "ownership_type_too_large",
    "non_ascii_idents",
    "clippy::unchecked_time_subtraction",
    "clippy::wildcard_enum_match_arm",
    "clippy::shadow_same",
    "clippy::shadow_reuse",
    "clippy::shadow_unrelated",
    "clippy::large_stack_arrays",
    "clippy::large_stack_frames",
    "clippy::large_types_passed_by_value",
    "clippy::infinite_loop",
    "clippy::mem_forget",
    "clippy::undocumented_unsafe_blocks",
    "clippy::multiple_unsafe_ops_per_block",
    "clippy::wildcard_imports",
    "tigerstyle_nondeterminism",
    "tigerstyle_compound_assert",
    "tigerstyle_debug_assert",
    "tigerstyle_defaults",
    "tigerstyle_recursion",
    "tigerstyle_unbounded_channel",
    "tigerstyle_indirect_call",
    "tigerstyle_unbounded_iteration",
    "tigerstyle_runtime_allocation",
    "tigerstyle_native_width_field",
    "tigerstyle_assertion_density",
    "tigerstyle_const_invariant",
];
