use std::{
    error::Error,
    path::{Path, PathBuf},
};

use serde_json::Value;
use titania_core::LaneOutcome;
use titania_lanes::ast_grep_lane::{embedded_rule_ids, run};

type TestResult = Result<(), Box<dyn Error>>;

const FUNCTIONAL_YAML: &str = include_str!("../rules/functional.yml");
const BYPASS_YAML: &str = include_str!("../rules/bypass.yml");
const ARCHITECTURE_YAML: &str = include_str!("../rules/architecture.yml");
const ALL_YAML: [&str; 3] = [FUNCTIONAL_YAML, BYPASS_YAML, ARCHITECTURE_YAML];

type Hits = &'static [(&'static str, u64)];

const ARCHITECTURE_LOCATION_HITS: Hits = &[
    ("ARCHITECTURE_IMPORT_CORE_INFRA", 8),
    ("ARCHITECTURE_IMPORT_CORE_FS", 2),
    ("ARCHITECTURE_IMPORT_CORE_FS", 3),
    ("ARCHITECTURE_IMPORT_CORE_FS", 4),
    ("ARCHITECTURE_IMPORT_CORE_TIME", 7),
    ("ARCHITECTURE_IMPORT_CORE_RANDOM", 1),
    ("ARCHITECTURE_IMPORT_CORE_PROCESS", 5),
    ("ARCHITECTURE_IMPORT_CORE_PROCESS", 30),
    ("ARCHITECTURE_EFFECT_CORE_ASYNC", 12),
    ("ARCHITECTURE_EFFECT_CORE_STATE", 6),
    ("ARCHITECTURE_EFFECT_CORE_STATE", 10),
];

const ARCHITECTURE_LOCATION_FIXTURES: [&str; 3] = [
    "src/core/architecture_core_violations.rs",
    "src/domain/architecture_domain_violations.rs",
    "crates/x-domain/src/architecture_x_domain_violations.rs",
];

const VIOLATION_HITS: &[(&str, Hits)] = &[
    (
        "BOUNDED_EXECUTION_UNBOUNDED_LOOP",
        &[("BOUNDED_EXECUTION_UNBOUNDED_LOOP", 4), ("BOUNDED_EXECUTION_UNBOUNDED_LOOP", 13)],
    ),
    (
        "BOUNDED_EXECUTION_UNBOUNDED_ITERATOR",
        &[("BOUNDED_EXECUTION_UNBOUNDED_ITERATOR", 3), ("BOUNDED_EXECUTION_UNBOUNDED_ITERATOR", 7)],
    ),
    ("FUNC_NESTING_DEPTH", &[("FUNC_NESTING_DEPTH", 2)]),
    ("FUNC_RECURSION_DIRECT", &[("FUNC_RECURSION_DIRECT", 2), ("FUNC_RECURSION_DIRECT", 10)]),
    (
        "FUNC_PRINT_STDOUT",
        &[("FUNC_PRINT_STDOUT", 3), ("FUNC_PRINT_STDOUT", 4), ("FUNC_PRINT_STDOUT", 8)],
    ),
    ("FUNC_PRINT_STDERR", &[("FUNC_PRINT_STDERR", 3), ("FUNC_PRINT_STDERR", 7)]),
    ("FUNC_WILDCARD_IMPORT", &[("FUNC_WILDCARD_IMPORT", 2), ("FUNC_WILDCARD_IMPORT", 4)]),
    ("FUNC_UNWRAP_OR", &[("FUNC_UNWRAP_OR", 3), ("FUNC_UNWRAP_OR", 7), ("FUNC_UNWRAP_OR", 11)]),
    ("FUNC_RESULT_STRING", &[("FUNC_RESULT_STRING", 2), ("FUNC_RESULT_STRING", 11)]),
    ("BYPASS_ALLOW_ATTR", &[("BYPASS_ALLOW_ATTR", 2), ("BYPASS_ALLOW_ATTR", 7)]),
    ("BYPASS_EXPECT_ATTR", &[("BYPASS_EXPECT_ATTR", 4), ("BYPASS_EXPECT_ATTR", 9)]),
    ("BYPASS_CFG_ATTR_ALLOW", &[("BYPASS_CFG_ATTR_ALLOW", 2), ("BYPASS_CFG_ATTR_ALLOW", 7)]),
    ("BYPASS_CRATE_ALLOW", &[("BYPASS_CRATE_ALLOW", 2), ("BYPASS_CRATE_ALLOW", 3)]),
    ("BYPASS_CRATE_EXPECT", &[("BYPASS_CRATE_EXPECT", 2)]),
    (
        "BYPASS_INLINE_SUPPRESSION",
        &[
            ("BYPASS_INLINE_SUPPRESSION", 1),
            ("BYPASS_INLINE_SUPPRESSION", 5),
            ("BYPASS_INLINE_SUPPRESSION", 9),
        ],
    ),
    ("BYPASS_GENERATED_INCLUDE", &[("BYPASS_GENERATED_INCLUDE", 3)]),
    (
        "ARCHITECTURE_IMPORT_CORE_INFRA",
        &[
            ("FUNC_WILDCARD_IMPORT", 2),
            ("ARCHITECTURE_IMPORT_CORE_INFRA", 2),
            ("ARCHITECTURE_EFFECT_CORE_ASYNC", 4),
        ],
    ),
    (
        "ARCHITECTURE_IMPORT_CORE_FS",
        &[("FUNC_WILDCARD_IMPORT", 2), ("ARCHITECTURE_IMPORT_CORE_FS", 2)],
    ),
    (
        "ARCHITECTURE_IMPORT_CORE_TIME",
        &[("FUNC_UNWRAP_OR", 5), ("ARCHITECTURE_IMPORT_CORE_TIME", 2)],
    ),
    ("ARCHITECTURE_IMPORT_CORE_RANDOM", &[("ARCHITECTURE_IMPORT_CORE_RANDOM", 2)]),
    (
        "ARCHITECTURE_IMPORT_CORE_PROCESS",
        &[("ARCHITECTURE_IMPORT_CORE_PROCESS", 2), ("ARCHITECTURE_IMPORT_CORE_PROCESS", 4)],
    ),
    (
        "ARCHITECTURE_EFFECT_CORE_ASYNC",
        &[
            ("ARCHITECTURE_IMPORT_CORE_INFRA", 8),
            ("ARCHITECTURE_EFFECT_CORE_ASYNC", 2),
            ("ARCHITECTURE_EFFECT_CORE_ASYNC", 4),
            ("ARCHITECTURE_EFFECT_CORE_ASYNC", 8),
        ],
    ),
    (
        "ARCHITECTURE_EFFECT_CORE_STATE",
        &[("ARCHITECTURE_EFFECT_CORE_STATE", 2), ("ARCHITECTURE_EFFECT_CORE_STATE", 4)],
    ),
];

const CFG_TEST_ORPHAN_FIXTURES: [&str; 2] = [
    "functional/allowed_for_in_cfg_test_module.rs",
    "functional/allowed_for_in_cfg_all_test_module.rs",
];

fn fixture(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("ast_grep")
        .join(relative)
}

fn family_dir(rule_id: &str) -> Result<&'static str, String> {
    if rule_id.starts_with("BOUNDED_EXECUTION_") || rule_id.starts_with("FUNC_") {
        Ok("functional")
    } else if rule_id.starts_with("BYPASS_") {
        Ok("bypass")
    } else if rule_id.starts_with("ARCHITECTURE_") {
        Ok("crates/example-core/src")
    } else {
        Err(format!("no fixture family for rule id {rule_id}"))
    }
}

fn fixture_for(rule_id: &str, kind: &str) -> Result<PathBuf, String> {
    let dir = family_dir(rule_id)?;
    Ok(fixture(&format!("{dir}/{}_{kind}.rs", rule_id.to_ascii_lowercase())))
}

fn finding_hits(outcome: LaneOutcome) -> Result<Vec<(String, u64)>, String> {
    match outcome {
        LaneOutcome::Findings { findings } => findings
            .iter()
            .map(|finding| {
                let location =
                    serde_json::to_value(finding.location()).map_err(|err| err.to_string())?;
                let line = location
                    .get("Span")
                    .and_then(|span| span.get("line_start"))
                    .and_then(Value::as_u64)
                    .ok_or_else(|| "finding has no span line_start".to_owned())?;
                Ok((finding.rule_id().as_str().to_owned(), line))
            })
            .collect(),
        LaneOutcome::Clean { .. } => Ok(Vec::new()),
        other => Err(format!("unexpected lane outcome: {other:?}")),
    }
}

fn lane_hits(catalogs: &[&'static str], path: &Path) -> Result<Vec<(String, u64)>, String> {
    let outcome = run(catalogs, &[path.to_path_buf()], &[]).map_err(|err| err.to_string())?;
    finding_hits(outcome)
}

fn owned(hits: Hits) -> Vec<(String, u64)> {
    hits.iter().map(|(id, line)| ((*id).to_owned(), *line)).collect()
}

fn check_violation(rule_id: &str) -> Result<(), String> {
    let expected = VIOLATION_HITS
        .iter()
        .find(|(id, _)| *id == rule_id)
        .map(|(_, hits)| owned(hits))
        .ok_or_else(|| format!("no expected hit list for {rule_id}"))?;
    if !expected.iter().any(|(id, _)| id == rule_id) {
        return Err(format!("expected hit list for {rule_id} never names it"));
    }
    let path = fixture_for(rule_id, "violation")?;
    let actual = lane_hits(&ALL_YAML, &path)?;
    if actual == expected {
        Ok(())
    } else {
        Err(format!("{} fired {actual:?}, expected {expected:?}", path.display()))
    }
}

fn check_clean(rule_id: &str) -> Result<(), String> {
    let path = fixture_for(rule_id, "clean")?;
    let ids = lane_hits(&ALL_YAML, &path)?;
    if ids.is_empty() {
        Ok(())
    } else {
        Err(format!("clean fixture {} fired {ids:?}", path.display()))
    }
}

fn collect_failures(check: fn(&str) -> Result<(), String>) -> Vec<String> {
    embedded_rule_ids()
        .filter_map(|rule_id| check(rule_id).err().map(|err| format!("{rule_id}: {err}")))
        .collect()
}

#[test]
fn every_embedded_rule_has_a_violation_fixture_with_the_exact_full_catalog_hit_list() -> TestResult
{
    let ids = embedded_rule_ids().count();
    assert!(ids > 0, "embedded ast-grep catalog must enumerate rule ids");
    assert_eq!(VIOLATION_HITS.len(), ids, "every embedded rule needs an expected hit list");
    let failures = collect_failures(check_violation);
    assert!(failures.is_empty(), "violation matrix failures: {failures:#?}");
    Ok(())
}

#[test]
fn every_embedded_rule_has_a_clean_fixture_with_zero_findings() -> TestResult {
    let ids = embedded_rule_ids().count();
    assert!(ids > 0, "embedded ast-grep catalog must enumerate rule ids");
    let failures = collect_failures(check_clean);
    assert!(failures.is_empty(), "clean matrix failures: {failures:#?}");
    Ok(())
}

#[test]
fn architecture_rules_fire_exactly_under_core_domain_and_x_domain_paths() -> TestResult {
    let expected = owned(ARCHITECTURE_LOCATION_HITS);
    for relative in ARCHITECTURE_LOCATION_FIXTURES {
        let actual = lane_hits(&[ARCHITECTURE_YAML], &fixture(relative))
            .map_err(|err| format!("{relative}: {err}"))?;
        assert_eq!(actual, expected, "architecture hit list for {relative}");
    }
    Ok(())
}

#[test]
fn for_loops_inside_cfg_test_modules_produce_no_findings() -> TestResult {
    for relative in CFG_TEST_ORPHAN_FIXTURES {
        let hits = lane_hits(&ALL_YAML, &fixture(relative))?;
        assert!(hits.is_empty(), "{relative} must be clean under the full catalog, got {hits:?}");
    }
    Ok(())
}
