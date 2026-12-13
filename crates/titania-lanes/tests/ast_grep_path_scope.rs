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
