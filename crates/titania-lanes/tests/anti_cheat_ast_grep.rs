use std::error::Error;

use titania_core::LaneOutcome;

type TestResult = Result<(), Box<dyn Error>>;

const LOOP: &str = "BOUNDED_EXECUTION_UNBOUNDED_LOOP";
const UNWRAP_OR: &str = "FUNC_UNWRAP_OR";
const PRINT_STDOUT: &str = "FUNC_PRINT_STDOUT";
const PRINT_STDERR: &str = "FUNC_PRINT_STDERR";
const WILDCARD: &str = "FUNC_WILDCARD_IMPORT";
const RESULT_STRING: &str = "FUNC_RESULT_STRING";
const ALLOW: &str = "BYPASS_ALLOW_ATTR";
const CRATE_ALLOW: &str = "BYPASS_CRATE_ALLOW";
const CFG_ATTR_ALLOW: &str = "BYPASS_CFG_ATTR_ALLOW";

fn rules_yaml() -> [&'static str; 3] {
    [
        include_str!("../rules/functional.yml"),
        include_str!("../rules/bypass.yml"),
        include_str!("../rules/architecture.yml"),
    ]
}

fn hits(relative: &str, source: &str) -> Result<Vec<(String, u64)>, Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("ast_grep").join(relative);
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&file, source)?;
    let outcome = titania_lanes::ast_grep_lane::run(&rules_yaml(), &[file], &[])?;
    Ok(match outcome {
        LaneOutcome::Findings { findings } => findings
            .iter()
            .map(|finding| {
                let location = serde_json::to_value(finding.location()).unwrap_or_default();
                let line = location
                    .get("Span")
                    .and_then(|span| span.get("line_start"))
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0);
                (finding.rule_id().as_str().to_owned(), line)
            })
            .collect(),
        _ => Vec::new(),
    })
}

fn production(source: &str) -> Result<Vec<(String, u64)>, Box<dyn Error>> {
    hits("src/lib.rs", source)
}

fn expect_one(source: &str, rule: &str, line: u64) -> TestResult {
    assert_eq!(production(source)?, vec![(rule.to_owned(), line)], "source: {source}");
    Ok(())
}

fn expect_clean(source: &str) -> TestResult {
    assert_eq!(production(source)?, Vec::new(), "honest source must not be flagged: {source}");
    Ok(())
}

#[test]
fn labelled_loop_is_unbounded_loop() -> TestResult {
    expect_one("fn f() {\n    'a: loop {\n        break 'a;\n    }\n}\n", LOOP, 2)
}

#[test]
fn labelled_while_is_unbounded_loop() -> TestResult {
    expect_one("fn f(c: bool) {\n    'a: while c {}\n}\n", LOOP, 2)
}

#[test]
fn labelled_while_let_and_plain_while_let_stay_allowed() -> TestResult {
    expect_clean(
        "fn f(mut it: std::vec::IntoIter<i32>) { 'a: while let Some(_x) = it.next() { break 'a; } }\n",
    )?;
    expect_clean("fn f(mut it: std::vec::IntoIter<i32>) { while let Some(_x) = it.next() {} }\n")
}

#[test]
fn ufcs_unwrap_or_is_flagged() -> TestResult {
    expect_one("fn f(x: Option<i32>) -> i32 { Option::unwrap_or(x, 1) }\n", UNWRAP_OR, 1)?;
    expect_one("fn f(x: Option<i32>) -> i32 { <Option<i32>>::unwrap_or(x, 1) }\n", UNWRAP_OR, 1)
}

#[test]
fn ufcs_unwrap_or_default_is_flagged() -> TestResult {
    expect_one("fn f(r: Result<i32, ()>) -> i32 { Result::unwrap_or_default(r) }\n", UNWRAP_OR, 1)
}

#[test]
fn ufcs_on_a_non_unwrap_function_is_clean() -> TestResult {
    expect_clean("fn f() -> Option<i32> { Option::Some(1) }\n")?;
    expect_clean("fn f(x: Option<i32>) -> i32 { x.map_or(1, |v| v) }\n")
}

#[test]
fn qualified_std_println_is_flagged() -> TestResult {
    expect_one("fn f() {\n    std::println!(\"x\");\n}\n", PRINT_STDOUT, 2)?;
    expect_one("fn f() {\n    ::std::println!(\"x\");\n}\n", PRINT_STDOUT, 2)?;
    expect_one("fn f() {\n    std::eprintln!(\"x\");\n}\n", PRINT_STDERR, 2)
}

#[test]
fn nested_group_wildcard_import_is_flagged() -> TestResult {
    expect_one("use a::{b, c::*};\n", WILDCARD, 1)?;
    expect_one("use a::{b::*};\n", WILDCARD, 1)
}

#[test]
fn visibility_qualified_wildcard_import_is_flagged() -> TestResult {
    expect_one("pub(crate) use x::*;\n", WILDCARD, 1)
}

#[test]
fn explicit_imports_stay_clean() -> TestResult {
    expect_clean("use a::{b, c::d};\nfn f() {}\n")
}

#[test]
fn str_error_results_are_flagged() -> TestResult {
    expect_one("fn f() -> Result<(), &'static str> { Ok(()) }\n", RESULT_STRING, 1)?;
    expect_one("fn f() -> Result<(), Box<str>> { Ok(()) }\n", RESULT_STRING, 1)?;
    expect_one("type R<T> = Result<T, String>;\n", RESULT_STRING, 1)
}

#[test]
fn typed_error_results_stay_clean() -> TestResult {
    expect_clean("fn f() -> Result<(), Box<dyn std::error::Error>> { Ok(()) }\n")?;
    expect_clean("fn f() -> Result<(), std::io::Error> { Ok(()) }\n")
}

#[test]
fn loop_unwrap_or_and_println_inside_macro_rules_are_flagged() -> TestResult {
    expect_one("macro_rules! m {\n    () => {\n        loop { break; }\n    };\n}\n", LOOP, 3)?;
    expect_one(
        "macro_rules! m {\n    ($x:expr) => {\n        $x.unwrap_or(1)\n    };\n}\n",
        UNWRAP_OR,
        3,
    )?;
    expect_one(
        "macro_rules! m {\n    () => {\n        println!(\"x\")\n    };\n}\n",
        PRINT_STDOUT,
        3,
    )
}

#[test]
fn macro_body_while_let_and_write_stay_clean() -> TestResult {
    expect_clean(
        "macro_rules! m {\n    () => {\n        while let Some(_x) = it.next() {}\n    };\n}\n",
    )?;
    expect_clean("macro_rules! m {\n    ($f:expr) => {\n        write!($f, \"x\")\n    };\n}\n")
}

#[test]
fn allow_attribute_inside_macro_body_is_flagged() -> TestResult {
    expect_one(
        "macro_rules! m {\n    () => {\n        #[allow(dead_code)]\n        fn g() {}\n    };\n}\n",
        ALLOW,
        3,
    )
}

#[test]
fn cfg_attr_with_several_arguments_granting_allow_is_flagged() -> TestResult {
    expect_one("#[cfg_attr(unix, warn(x), allow(dead_code))]\nfn f() {}\n", CFG_ATTR_ALLOW, 1)
}

#[test]
fn crate_allow_with_several_lints_is_flagged() -> TestResult {
    expect_one("#![allow(dead_code, unused)]\nfn f() {}\n", CRATE_ALLOW, 1)
}

#[test]
fn test_only_cfg_forms_are_not_flagged() -> TestResult {
    expect_clean("#[cfg(all(test))]\nfn f() { loop {} }\n")?;
    expect_clean("#[cfg(all(unix, test, feature = \"x\"))]\nfn f() { loop {} }\n")?;
    expect_clean("#[cfg(all(test, feature = \"x\"))]\nfn f() { loop {} }\n")?;
    expect_clean("#[cfg(all(unix, test))]\nfn f() { loop {} }\n")
}

#[test]
fn code_that_ships_in_non_test_builds_is_still_flagged() -> TestResult {
    expect_one("#[cfg(any(test, feature = \"x\"))]\nfn f() { loop {} }\n", LOOP, 2)?;
    expect_one("#[cfg(not(test))]\nfn f() { loop {} }\n", LOOP, 2)?;
    expect_one("#[cfg(any(test, not(test)))]\nfn f() { loop {} }\n", LOOP, 2)?;
    expect_one("#[cfg(all(unix, not(test)))]\nfn f() { loop {} }\n", LOOP, 2)?;
    expect_one("mod tests {\n    fn f() { loop {} }\n}\n", LOOP, 2)?;
    expect_one("#[my::test]\nfn f() { loop {} }\n", LOOP, 2)?;
    expect_one("#[cfg_attr(test, derive(Debug))]\nfn f() { loop {} }\n", LOOP, 2)?;
    expect_one("#[doc = \"cfg(test)\"]\nfn f() { loop {} }\n", LOOP, 2)
}

#[test]
fn production_paths_are_not_exempt_from_structural_rules() -> TestResult {
    let source = "fn f() { loop {} }\n";
    for path in [
        "src/tests/mod.rs",
        "src/benches/x.rs",
        "src/examples/x.rs",
        "src/build.rs",
        "crates/x/src/fixtures/y.rs",
        "crates/x/src/target/mod.rs",
    ] {
        assert_eq!(hits(path, source)?, vec![(LOOP.to_owned(), 1)], "{path}");
    }
    Ok(())
}
