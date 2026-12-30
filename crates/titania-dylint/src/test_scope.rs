use rustc_ast::{
    AttrItemKind, AttrKind, Attribute, EarlyParsedAttribute, Item, ItemKind,
    attr::data_structures::CfgEntry,
};
use rustc_hir::{HirId, Node, attrs::AttributeKind};
use rustc_lint::LateContext;
use rustc_span::sym;

pub(crate) fn is_cfg_test_module(item: &Item) -> bool {
    matches!(item.kind, ItemKind::Mod(..)) && item.attrs.iter().any(is_cfg_test_attr)
}

pub(crate) fn is_cfg_test_attr(attr: &Attribute) -> bool {
    let AttrKind::Normal(normal) = &attr.kind else {
        return false;
    };
    if let AttrItemKind::Parsed(EarlyParsedAttribute::CfgTrace(entry)) = &normal.item.args {
        return is_test_entry(entry);
    }
    attr.has_name(sym::cfg)
        && attr.meta_item_list().is_some_and(
            |items| matches!(items.as_slice(), [only] if only.has_name(sym::test) && only.is_word()),
        )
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
