use std::{
    collections::BTreeSet,
    error::Error,
    path::{Path, PathBuf},
};

use titania_core::LaneOutcome;
use titania_lanes::ast_grep_lane::{embedded_rule_ids, run};

type TestResult = Result<(), Box<dyn Error>>;

const FUNCTIONAL_YAML: &str = include_str!("../rules/functional.yml");
const BYPASS_YAML: &str = include_str!("../rules/bypass.yml");
const ARCHITECTURE_YAML: &str = include_str!("../rules/architecture.yml");
const ALL_YAML: [&str; 3] = [FUNCTIONAL_YAML, BYPASS_YAML, ARCHITECTURE_YAML];

const ARCHITECTURE_LOCATION_FIXTURES: [&str; 3] = [
    "src/core/architecture_core_violations.rs",
    "src/domain/architecture_domain_violations.rs",
    "crates/x-domain/src/architecture_x_domain_violations.rs",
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

fn rule_document(rule_id: &str) -> Result<&'static str, String> {
    ALL_YAML
        .iter()
        .flat_map(|yaml| yaml.split("\n---\n"))
        .find(|document| document.lines().any(|line| line.strip_prefix("id: ") == Some(rule_id)))
        .ok_or_else(|| format!("no catalog document declares {rule_id}"))
}

fn finding_ids(outcome: LaneOutcome) -> Result<Vec<String>, String> {
    match outcome {
        LaneOutcome::Findings { findings } => {
            Ok(findings.iter().map(|finding| finding.rule_id().as_str().to_owned()).collect())
        }
        LaneOutcome::Clean { .. } => Ok(Vec::new()),
        other => Err(format!("unexpected lane outcome: {other:?}")),
    }
}

fn lane_ids(catalogs: &[&'static str], path: &Path) -> Result<Vec<String>, String> {
    let outcome = run(catalogs, &[path.to_path_buf()], &[]).map_err(|err| err.to_string())?;
    finding_ids(outcome)
}

fn check_violation(rule_id: &str) -> Result<(), String> {
    let document = rule_document(rule_id)?;
    let path = fixture_for(rule_id, "violation")?;
    let ids = lane_ids(&[document], &path)?;
    if ids.is_empty() {
        return Err(format!("violation fixture {} fired no findings", path.display()));
    }
    ids.iter().find(|id| id.as_str() != rule_id).map_or(Ok(()), |other| {
        Err(format!("violation fixture fired {other} while isolating {rule_id}"))
    })
}

fn check_clean(rule_id: &str) -> Result<(), String> {
    let path = fixture_for(rule_id, "clean")?;
    let ids = lane_ids(&ALL_YAML, &path)?;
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
fn every_embedded_rule_has_a_violation_fixture_that_fires_only_that_rule() -> TestResult {
    let ids = embedded_rule_ids().count();
    assert!(ids > 0, "embedded ast-grep catalog must enumerate rule ids");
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
fn architecture_rules_fire_under_core_domain_and_x_domain_paths() -> TestResult {
    let expected: BTreeSet<String> = embedded_rule_ids()
        .filter(|id| id.starts_with("ARCHITECTURE_"))
        .map(str::to_owned)
        .collect();
    assert!(!expected.is_empty(), "catalog must contain architecture rules");
    for relative in ARCHITECTURE_LOCATION_FIXTURES {
        let ids = lane_ids(&[ARCHITECTURE_YAML], &fixture(relative))
            .map_err(|err| format!("{relative}: {err}"))?;
        let fired: BTreeSet<String> = ids.into_iter().collect();
        assert_eq!(fired, expected, "architecture rules must all fire for {relative}");
    }
    Ok(())
}

#[test]
fn for_loops_inside_cfg_test_modules_produce_no_findings() -> TestResult {
    for relative in CFG_TEST_ORPHAN_FIXTURES {
        let ids = lane_ids(&ALL_YAML, &fixture(relative))?;
        assert!(ids.is_empty(), "{relative} must be clean under the full catalog, got {ids:?}");
    }
    Ok(())
}
