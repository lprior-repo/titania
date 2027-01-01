use rustc_ast::{AttrKind, Attribute, Item, ItemKind, attr::data_structures::CfgEntry};
use rustc_hir::{HirId, Node, attrs::AttributeKind};
use rustc_lint::LateContext;
use rustc_span::sym;

pub(crate) fn is_cfg_test_module(item: &Item) -> bool {
    matches!(item.kind, ItemKind::Mod(..)) && item.attrs.iter().any(is_cfg_test_attr)
}

pub(crate) fn is_cfg_test_attr(attr: &Attribute) -> bool {
    if let Some(entry) = cfg_trace(attr) {
        return is_test_entry(entry);
    }
    attr.has_name(sym::cfg)
        && attr.meta_item_list().is_some_and(
            |items| matches!(items.as_slice(), [only] if only.has_name(sym::test) && only.is_word()),
        )
}

#[rustversion::since(2026-08-20)]
fn cfg_trace(attr: &Attribute) -> Option<&CfgEntry> {
    let AttrKind::Synthetic(synthetic) = &attr.kind else { return None };
    let rustc_ast::SyntheticAttr::CfgTrace(entry) = synthetic.as_ref() else { return None };
    Some(entry)
}

#[rustversion::before(2026-08-20)]
fn cfg_trace(attr: &Attribute) -> Option<&CfgEntry> {
    use rustc_ast::{AttrItemKind, EarlyParsedAttribute};
    let AttrKind::Normal(normal) = &attr.kind else {
        return None;
    };
    let AttrItemKind::Parsed(EarlyParsedAttribute::CfgTrace(entry)) = &normal.item.args else {
        return None;
    };
    Some(entry)
}

const fn is_test_entry(entry: &CfgEntry) -> bool {
    matches!(entry, CfgEntry::NameValue { name: sym::test, value: None, .. })
}

pub(crate) fn in_test_module(cx: &LateContext<'_>, hir_id: HirId) -> bool {
    cx.tcx.hir_parent_iter(hir_id).any(|(parent, node)| {
        matches!(node, Node::Item(item) if matches!(item.kind, rustc_hir::ItemKind::Mod(..)))
            && cx.tcx.hir_attrs(parent).iter().any(is_cfg_test_trace)
    })
}

fn is_cfg_test_trace(attr: &rustc_hir::Attribute) -> bool {
    let rustc_hir::Attribute::Parsed(AttributeKind::CfgTrace(entries)) = attr else {
        return false;
    };
    entries.iter().any(|(entry, _)| is_test_entry(entry))
}
