use std::path::Path;

use titania_core::WorkspacePath;

use super::{RuleDef, RuleFamily, RuleScope};

const EXEMPT_FILE: &str = "crates/titania-lanes/src/ast_grep_lane/rules/detector_tests.rs";

const CRATE_ROOT_EXCLUDED_DIRS: &[&str] = &["tests/", "benches/", "examples/"];

#[derive(Debug, Clone, Copy)]
pub(in crate::ast_grep_lane) enum CrateRoots<'a> {
    Inferred,
    Known(&'a [String]),
}

pub(super) fn rule_applies(
    rule: &RuleDef,
    workspace_path: &WorkspacePath,
    roots: CrateRoots<'_>,
) -> bool {
    let path = workspace_path.as_str();
    is_rust_source(path)
        && !(path == EXEMPT_FILE && is_meta_code_path(path))
        && !is_rule_ignored(rule.id, path)
        && scope_matches(rule.scope, path)
        && !(rule.family == RuleFamily::Structural && is_structural_exclusion_path(path, roots))
}

fn is_rust_source(path: &str) -> bool {
    Path::new(path).extension().is_some_and(|ext| ext == "rs")
}

fn is_structural_exclusion_path(path: &str, roots: CrateRoots<'_>) -> bool {
    let crate_relative = crate_relative_path(path, roots);
    crate_relative == "build.rs"
        || CRATE_ROOT_EXCLUDED_DIRS.iter().any(|dir| crate_relative.starts_with(*dir))
}

fn crate_relative_path<'p>(path: &'p str, roots: CrateRoots<'_>) -> &'p str {
    match roots {
        CrateRoots::Inferred => inferred_relative_path(path),
        CrateRoots::Known(known) => known_relative_path(path, known),
    }
}

fn inferred_relative_path(path: &str) -> &str {
    path.strip_prefix("crates/")
        .and_then(|rest| rest.split_once('/'))
        .map_or(path, |(_, relative)| relative)
}

fn known_relative_path<'p>(path: &'p str, roots: &[String]) -> &'p str {
    roots
        .iter()
        .filter_map(|root| strip_crate_root(path, root).map(|relative| (root.len(), relative)))
        .max_by_key(|(depth, _)| *depth)
        .map_or(path, |(_, relative)| relative)
}

fn strip_crate_root<'p>(path: &'p str, root: &str) -> Option<&'p str> {
    let root = root.trim_end_matches('/');
    if root.is_empty() {
        return Some(path);
    }
    path.strip_prefix(root).and_then(|rest| rest.strip_prefix('/'))
}

fn is_meta_code_path(path: &str) -> bool {
    path.split('/').collect::<Vec<_>>().windows(2).any(|pair| pair == ["ast_grep_lane", "rules"])
}

fn is_rule_ignored(rule_id: &str, path: &str) -> bool {
    if rule_id == "FUNC_WILDCARD_IMPORT" && path.starts_with("verification/verus/") {
        return true;
    }
    false
}

fn scope_matches(scope: RuleScope, path: &str) -> bool {
    match scope {
        RuleScope::ProductionRust => true,
        RuleScope::CoreDomainRust => is_core_domain_path(path),
    }
}

fn is_core_domain_path(path: &str) -> bool {
    path.starts_with("src/core/")
        || path.starts_with("src/domain/")
        || path.strip_prefix("crates/").is_some_and(crate_path_is_core_domain)
}

fn crate_path_is_core_domain(rest: &str) -> bool {
    rest.split_once('/').is_some_and(|(crate_name, crate_rest)| {
        (crate_name.ends_with("-core") || crate_name.ends_with("-domain"))
            && crate_rest.starts_with("src/")
    })
}

#[cfg(test)]
mod scope_tests {
    use super::{is_core_domain_path, is_meta_code_path};

    #[test]
    fn meta_code_path_matches_segment_sequence_anywhere() {
        assert!(is_meta_code_path("crates/titania-lanes/src/ast_grep_lane/rules/detectors.rs"));
        assert!(is_meta_code_path("ast_grep_lane/rules/detectors.rs"));
        assert!(is_meta_code_path("some/other/layout/ast_grep_lane/rules/filters.rs"));
        assert!(is_meta_code_path("/abs/checkout/ast_grep_lane/rules/architecture.yml.rs"));
    }

    #[test]
    fn meta_code_path_rejects_merely_similar_paths() {
        assert!(!is_meta_code_path("ast_grep_lane/rules_evil/detectors.rs"));
        assert!(!is_meta_code_path("crates/titania-lanes/src/ast_grep_lane/rules_evil/x.rs"));
        assert!(!is_meta_code_path("crates/titania-lanes/src/ast_grep_lane/rulesx/y.rs"));
        assert!(!is_meta_code_path("crates/titania-lanes/src/ast_grep_lane/detectors.rs"));
        assert!(!is_meta_code_path("crates/example-core/src/ast_grep_lane/mod.rs"));
    }

    #[test]
    fn tn_bvv7_designated_core_paths_are_in_scope() {
        assert!(is_core_domain_path("src/core/classify.rs"));
        assert!(is_core_domain_path("src/domain/receipt.rs"));
        assert!(is_core_domain_path("crates/titania-core/src/lib.rs"));
        assert!(is_core_domain_path("crates/titania-core/src/finding/repair_catalog.rs"));
        assert!(is_core_domain_path("crates/billing-domain/src/invoice.rs"));
    }

    #[test]
    fn tn_bvv7_shell_paths_are_out_of_scope() {
        assert!(!is_core_domain_path("crates/titania-lanes/src/ast_grep_lane.rs"));
        assert!(!is_core_domain_path("crates/titania-check/src/main.rs"));
        assert!(!is_core_domain_path("crates/titania-core/tests/effect_boundary.rs"));
        assert!(!is_core_domain_path("src/main.rs"));
        assert!(!is_core_domain_path("crates/titania-core/build.rs"));
    }
}

#[cfg(test)]
mod crate_root_tests {
    use titania_core::WorkspacePath;

    use super::{CrateRoots, rule_applies};
    use crate::ast_grep_lane::rules::RULES;

    const LOOP: &str = "BOUNDED_EXECUTION_UNBOUNDED_LOOP";
    const ALLOW: &str = "BYPASS_ALLOW_ATTR";

    fn applies(rule_id: &str, path: &str, roots: CrateRoots<'_>) -> bool {
        let rule = RULES.iter().find(|rule| rule.id == rule_id).expect("rule exists");
        let workspace_path = WorkspacePath::new(path).expect("valid workspace path");
        rule_applies(rule, &workspace_path, roots)
    }

    fn roots(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn root_level_single_crate_excludes_only_its_own_root_dirs() {
        let known = roots(&[""]);
        let known = CrateRoots::Known(&known);
        assert!(!applies(LOOP, "tests/x.rs", known));
        assert!(!applies(LOOP, "benches/x.rs", known));
        assert!(!applies(LOOP, "examples/x.rs", known));
        assert!(!applies(LOOP, "build.rs", known));
        assert!(applies(LOOP, "src/tests/x.rs", known));
        assert!(applies(LOOP, "src/build.rs", known));
        assert!(applies(LOOP, "src/lib.rs", known));
    }

    #[test]
    fn nested_package_anchors_at_its_own_manifest_directory() {
        let known = roots(&["crates/a", "crates/a/b"]);
        let known = CrateRoots::Known(&known);
        assert!(!applies(LOOP, "crates/a/b/tests/x.rs", known));
        assert!(!applies(LOOP, "crates/a/b/build.rs", known));
        assert!(!applies(LOOP, "crates/a/tests/x.rs", known));
        assert!(applies(LOOP, "crates/a/b/src/tests/x.rs", known));
        assert!(applies(LOOP, "crates/a/src/b/tests/x.rs", known));
    }

    #[test]
    fn member_outside_crates_dir_is_anchored() {
        let known = roots(&["", "fuzz"]);
        let known = CrateRoots::Known(&known);
        assert!(!applies(LOOP, "fuzz/tests/x.rs", known));
        assert!(!applies(LOOP, "fuzz/build.rs", known));
        assert!(applies(LOOP, "fuzz/fuzz_targets/x.rs", known));
        assert!(applies(LOOP, "fuzz/src/tests/x.rs", known));
    }

    #[test]
    fn root_prefix_must_end_on_a_path_segment() {
        let known = roots(&["crates/a"]);
        let known = CrateRoots::Known(&known);
        assert!(applies(LOOP, "crates/ab/tests/x.rs", known));
    }

    #[test]
    fn fixtures_directory_is_not_a_structural_exclusion() {
        let known = roots(&["crates/a"]);
        assert!(applies(LOOP, "crates/a/fixtures/x.rs", CrateRoots::Known(&known)));
        assert!(applies(LOOP, "crates/a/fixtures/x.rs", CrateRoots::Inferred));
    }

    #[test]
    fn bypass_rules_apply_under_every_excluded_location() {
        let known = roots(&["", "crates/a"]);
        let known = CrateRoots::Known(&known);
        ["tests/x.rs", "crates/a/tests/x.rs", "crates/a/benches/x.rs", "crates/a/build.rs"]
            .iter()
            .for_each(|path| assert!(applies(ALLOW, path, known), "{path}"));
    }
}

#[cfg(test)]
mod tests {
    use super::is_rule_ignored;

    #[test]
    fn only_wildcard_imports_under_verus_are_ignored() {
        assert!(is_rule_ignored("FUNC_WILDCARD_IMPORT", "verification/verus/receipt_schema.rs"));
        assert!(!is_rule_ignored("FUNC_UNWRAP_OR", "verification/verus/receipt_schema.rs"));
        assert!(!is_rule_ignored("FUNC_WILDCARD_IMPORT", "src/lib.rs"));
    }
}
