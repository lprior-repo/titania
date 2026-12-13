use std::{error::Error, path::PathBuf};

use titania_core::LaneOutcome;

type TestResult = Result<(), Box<dyn Error>>;

const FUNCTIONAL_YAML: &str = include_str!("../rules/functional.yml");
const BYPASS_YAML: &str = include_str!("../rules/bypass.yml");

fn fixture(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("ast_grep")
        .join(relative)
}

fn rule_ids_for(yaml: &'static str, relative: &str) -> Result<Vec<String>, Box<dyn Error>> {
    let outcome = titania_lanes::ast_grep_lane::run(&[yaml], &[fixture(relative)], &[])?;
    Ok(match outcome {
        LaneOutcome::Findings { findings } => {
            findings.iter().map(|finding| finding.rule_id().as_str().to_owned()).collect()
        }
        LaneOutcome::Clean { .. } => Vec::new(),
        other => return Err(format!("unexpected lane outcome for {relative}: {other:?}").into()),
    })
}

const LOOP_RULE: &str = "BOUNDED_EXECUTION_UNBOUNDED_LOOP";
const ALLOW_RULE: &str = "BYPASS_ALLOW_ATTR";

#[test]
fn allow_attr_in_src_tests_module_fires_bypass_rule() -> TestResult {
    let ids =
        rule_ids_for(BYPASS_YAML, "crates/example-core/src/tests/allow_attr_in_src_tests.rs")?;
    assert_eq!(ids, [ALLOW_RULE], "src/tests/ is production source; BYPASS_ALLOW_ATTR must fire");
    Ok(())
}

#[test]
fn loop_in_crate_tests_dir_does_not_fire_structural_loop_rule() -> TestResult {
    let ids = rule_ids_for(FUNCTIONAL_YAML, "crates/example-core/tests/loop_in_crate_tests.rs")?;
    assert_eq!(ids, Vec::<String>::new(), "crate-root tests/ is excluded from structural rules");
    Ok(())
}

#[test]
fn loop_in_src_tests_dir_fires_structural_loop_rule() -> TestResult {
    let ids = rule_ids_for(FUNCTIONAL_YAML, "crates/example-core/src/tests/loop_in_src_tests.rs")?;
    assert_eq!(ids, [LOOP_RULE], "src/tests/ is not the crate-root tests/ and must be scanned");
    Ok(())
}

#[test]
fn allow_attr_in_crate_tests_dir_still_fires_bypass_rule() -> TestResult {
    let ids = rule_ids_for(BYPASS_YAML, "crates/example-core/tests/allow_attr_in_crate_tests.rs")?;
    assert_eq!(ids, [ALLOW_RULE], "BYPASS_ALLOW_ATTR applies on any item, including tests/");
    Ok(())
}

#[test]
fn loop_in_crate_build_script_is_excluded_from_structural_rules() -> TestResult {
    let ids = rule_ids_for(FUNCTIONAL_YAML, "crates/example-core/build.rs")?;
    assert_eq!(ids, Vec::<String>::new(), "crate-root build.rs is excluded from structural rules");
    Ok(())
}

#[test]
fn loop_in_src_build_module_is_scanned_by_structural_rules() -> TestResult {
    let ids = rule_ids_for(FUNCTIONAL_YAML, "crates/example-core/src/build.rs")?;
    assert_eq!(ids, [LOOP_RULE], "only the crate-root build.rs is excluded, not src/build.rs");
    Ok(())
}

const SPEC: &str = include_str!("../../../v1-spec.md");

fn spec_structural_rule_ids() -> Vec<String> {
    SPEC.split("### Structural rules")
        .nth(1)
        .and_then(|rest| rest.split("### Bypass detection rules").next())
        .map(|section| {
            section
                .lines()
                .filter(|line| line.starts_with("| `"))
                .filter_map(|line| line.split('`').nth(1))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn structural_rule_set_equals_the_spec_structural_table() {
    let mut spec = spec_structural_rule_ids();
    spec.sort();
    let mut actual =
        titania_lanes::ast_grep_lane::structural_rule_ids().map(str::to_owned).collect::<Vec<_>>();
    actual.sort();
    assert_eq!(spec.len(), 9, "spec section 6 lists nine structural rules");
    assert_eq!(actual, spec);
}

#[test]
fn every_rule_family_matches_its_id_prefix() {
    let structural = titania_lanes::ast_grep_lane::structural_rule_ids().collect::<Vec<_>>();
    titania_lanes::ast_grep_lane::embedded_rule_ids().for_each(|id| {
        let is_structural = structural.contains(&id);
        let prefixed = id.starts_with("BOUNDED_EXECUTION_") || id.starts_with("FUNC_");
        assert_eq!(is_structural, prefixed, "{id} family classification");
    });
}
