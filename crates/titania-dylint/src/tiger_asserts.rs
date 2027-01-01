use crate::{
    test_scope::is_cfg_test_attr,
    tigerstyle_surface::{is_core_span, mac_final_name},
};
use rustc_ast::{Attribute, MacCall, token::TokenKind, tokenstream::TokenTree};
use rustc_errors::DiagDecorator;
use rustc_lint::{EarlyContext, EarlyLintPass, LintContext, LintStore};
use rustc_session::{declare_lint, impl_lint_pass};
use rustc_span::sym;

declare_lint! {
    pub TIGERSTYLE_COMPOUND_ASSERT,
    Deny,
    "TIGERSTYLE_COMPOUND_ASSERT: core assertions must check a single condition"
}

declare_lint! {
    pub TIGERSTYLE_DEBUG_ASSERT,
    Deny,
    "TIGERSTYLE_DEBUG_ASSERT: core checks must survive release builds"
}

#[derive(Default)]
struct TigerAsserts {
    test_depth: usize,
}

impl_lint_pass!(TigerAsserts => [TIGERSTYLE_COMPOUND_ASSERT, TIGERSTYLE_DEBUG_ASSERT]);

pub(crate) fn register(store: &mut LintStore) {
    store.register_lints(&[TIGERSTYLE_COMPOUND_ASSERT, TIGERSTYLE_DEBUG_ASSERT]);
    store.register_pre_expansion_pass(|| -> Box<dyn EarlyLintPass> {
        Box::new(TigerAsserts::default())
    });
}

fn test_scope(attrs: &[Attribute]) -> usize {
    usize::from(attrs.iter().any(|attr| is_cfg_test_attr(attr) || attr.has_name(sym::test)))
}

impl EarlyLintPass for TigerAsserts {
    fn check_attributes(&mut self, _: &EarlyContext<'_>, attrs: &[Attribute]) {
        self.test_depth = self.test_depth.saturating_add(test_scope(attrs));
    }

    fn check_attributes_post(&mut self, _: &EarlyContext<'_>, attrs: &[Attribute]) {
        self.test_depth = self.test_depth.saturating_sub(test_scope(attrs));
    }

    fn check_mac(&mut self, cx: &EarlyContext<'_>, mac: &MacCall) {
        check_assertion(cx, mac, self.test_depth);
    }
}

fn check_assertion(cx: &EarlyContext<'_>, mac: &MacCall, test_depth: usize) {
    if test_depth != 0 || !is_core_span(cx, mac.span()) {
        return;
    }
    let (lint, message) = match mac_final_name(mac) {
        Some("assert") if compound_condition(mac) => (
            TIGERSTYLE_COMPOUND_ASSERT,
            "TIGERSTYLE_COMPOUND_ASSERT: check each invariant separately instead of combining conditions with && or ||",
        ),
        Some("debug_assert" | "debug_assert_eq" | "debug_assert_ne") => (
            TIGERSTYLE_DEBUG_ASSERT,
            "TIGERSTYLE_DEBUG_ASSERT: use a release-active invariant check in production core",
        ),
        _ => return,
    };
    cx.emit_span_lint(
        lint,
        mac.span(),
        DiagDecorator(|diag| {
            let _message = diag.primary_message(message);
        }),
    );
}

fn compound_condition(mac: &MacCall) -> bool {
    let condition = mac.args.tokens.iter().take_while(
        |tree| !matches!(tree, TokenTree::Token(token, _) if token.kind == TokenKind::Comma),
    );
    let mut pending: Vec<_> = condition.collect();
    std::iter::from_fn(|| pending.pop().map(|tree| logical_operator(tree, &mut pending)))
        .any(std::convert::identity)
}

fn logical_operator<'a>(tree: &'a TokenTree, pending: &mut Vec<&'a TokenTree>) -> bool {
    match tree {
        TokenTree::Token(token, _) => matches!(token.kind, TokenKind::AndAnd | TokenKind::OrOr),
        TokenTree::Delimited(_, _, _, tokens) => {
            pending.extend(tokens.iter());
            false
        }
    }
}
