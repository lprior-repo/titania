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
const EXPECT: &str = "BYPASS_EXPECT_ATTR";
const CRATE_EXPECT: &str = "BYPASS_CRATE_EXPECT";
const INCLUDE: &str = "BYPASS_GENERATED_INCLUDE";
const ITERATOR: &str = "BOUNDED_EXECUTION_UNBOUNDED_ITERATOR";
const RECURSION: &str = "FUNC_RECURSION_DIRECT";
const NESTING: &str = "FUNC_NESTING_DEPTH";
const CORE_FS: &str = "ARCHITECTURE_IMPORT_CORE_FS";
const CORE_TIME: &str = "ARCHITECTURE_IMPORT_CORE_TIME";
const CORE_PROCESS: &str = "ARCHITECTURE_IMPORT_CORE_PROCESS";
const CORE_INFRA: &str = "ARCHITECTURE_IMPORT_CORE_INFRA";
const CORE_STATE: &str = "ARCHITECTURE_EFFECT_CORE_STATE";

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
        LaneOutcome::Clean { .. } => Vec::new(),
        other => return Err(format!("unexpected lane outcome: {other:?}").into()),
    })
}

fn production(source: &str) -> Result<Vec<(String, u64)>, Box<dyn Error>> {
    hits("src/lib.rs", source)
}

fn expect_one(source: &str, rule: &str, line: u64) -> TestResult {
    assert_eq!(production(source)?, vec![(rule.to_owned(), line)], "source: {source}");
    Ok(())
}

fn expect_core(source: &str, expected: &[(&str, u64)]) -> TestResult {
    let expected: Vec<(String, u64)> =
        expected.iter().map(|(rule, line)| ((*rule).to_owned(), *line)).collect();
    assert_eq!(hits("src/core/x.rs", source)?, expected, "source: {source}");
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
fn owned_text_error_results_are_flagged() -> TestResult {
    expect_one("fn f() -> Result<(), Box<str>> { Ok(()) }\n", RESULT_STRING, 1)?;
    expect_one("type R<T> = Result<T, String>;\n", RESULT_STRING, 1)
}

#[test]
fn typed_error_results_stay_clean() -> TestResult {
    expect_clean("fn f() -> Result<(), Box<dyn std::error::Error>> { Ok(()) }\n")?;
    expect_clean("fn f() -> Result<(), &'static str> { Ok(()) }\n")?;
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

#[test]
fn only_one_of_titanias_own_test_files_is_exempt() -> TestResult {
    let source = "#[allow(dead_code)]\nfn f() { loop {} }\n";
    for path in [
        "src/ast_grep_lane/rules/evil.rs",
        "crates/titania-lanes/src/ast_grep_lane/rules/x.rs",
        "crates/x/src/ast_grep_lane/rules/detector_tests.rs",
    ] {
        let expected = vec![(LOOP.to_owned(), 2), (ALLOW.to_owned(), 1)];
        assert_eq!(hits(path, source)?, expected, "{path}");
    }
    let own = "crates/titania-lanes/src/ast_grep_lane/rules/detector_tests.rs";
    assert_eq!(hits(own, source)?, Vec::new());
    Ok(())
}

#[test]
fn test_inside_a_nested_any_does_not_hide_production_code() -> TestResult {
    for cfg in [
        "all(any(unix, test, windows), unix)",
        "all(unix, any(windows, test, unix))",
        "all(any(feature = \")\", test, feature = \"(\"), unix)",
        "all(feature = \",test,\", unix)",
    ] {
        expect_one(&format!("#[cfg({cfg})]\nfn f() {{ loop {{}} }}\n"), LOOP, 2)?;
    }
    expect_clean("#[cfg(all(any(unix, windows), test))]\nfn f() { loop {} }\n")
}

#[test]
fn a_parse_error_in_a_test_module_does_not_hide_what_follows() -> TestResult {
    let broken = "#[cfg(test)]\nmod t {\n    const OPEN: char = '{';\n    fn g() { let x = builtin # offset_of(A, b); loop {} }\n}\n";
    expect_clean(broken)?;
    expect_one(&format!("{broken}fn f() {{ loop {{}} }}\n"), LOOP, 6)?;
    let quotes = "#[cfg(test)]\nmod t {\n    const A: [char; 3] = ['\\u{0_1}','{','x'];\n    fn g() { loop {} }\n}\n";
    expect_clean(quotes)?;
    expect_one(&format!("{quotes}fn f() {{ loop {{}} }}\n"), LOOP, 6)?;
    let swallowed = "#[cfg(test)]\nmod t { m! { '\\u{0_1}','{' } }\npub fn f() { loop {} }\n";
    expect_one(swallowed, LOOP, 3)?;
    let one_line = "#[cfg(test)] mod t { const X: u8 = = 1; } fn f() { loop {} }\n";
    expect_one(one_line, LOOP, 1)?;
    let unclosed = "#[cfg(test)]\nfn t() { let a = = (1; }\nfn f() { loop {} }\n";
    expect_one(unclosed, LOOP, 3)
}

#[test]
fn raw_identifiers_do_not_hide_a_name() -> TestResult {
    expect_one("#[r#allow(dead_code)]\nfn f() {}\n", ALLOW, 1)?;
    expect_one("#[r#expect(dead_code)]\nfn f() {}\n", EXPECT, 1)?;
    expect_one("fn f() { r#println!(\"x\"); }\n", PRINT_STDOUT, 1)?;
    expect_one("fn f(n: u8) { r#f(n) }\n", RECURSION, 1)?;
    expect_one("fn f(x: Option<i32>) -> i32 { x.r#unwrap_or(1) }\n", UNWRAP_OR, 1)?;
    expect_one("use std::iter::repeat as r#loop;\nfn f() { r#loop(1); }\n", ITERATOR, 2)?;
    expect_core("fn f() { std::r#fs::read(\"x\"); }\n", &[(CORE_FS, 1)])
}

#[test]
fn raw_keyword_identifiers_and_raw_strings_stay_clean() -> TestResult {
    expect_clean("fn f(r#loop: u8, r#type: u8) -> u8 { r#loop ^ r#type }\n")?;
    expect_clean("fn f() -> &'static str { r#\"loop {} r#allow\"# }\n")
}

#[test]
fn every_cfg_attr_spelling_that_silences_a_lint_is_flagged() -> TestResult {
    for attribute in [
        "#[cfg_attr(unix, expect(dead_code))]",
        "#[cfg_attr(unix, cfg_attr(unix, allow(dead_code)))]",
        "#[core::prelude::v1::cfg_attr(unix, allow(dead_code))]",
        "#![cfg_attr(unix, allow(dead_code))]",
        "#![cfg_attr(unix, /* why */ expect(dead_code))]",
    ] {
        expect_one(&format!("{attribute}\nfn f() {{}}\n"), CFG_ATTR_ALLOW, 1)?;
        let body = format!("macro_rules! m {{\n    () => {{\n        {attribute}\n    }};\n}}\n");
        expect_one(&body, CFG_ATTR_ALLOW, 3)?;
    }
    Ok(())
}

#[test]
fn cfg_attr_without_a_silenced_lint_stays_clean() -> TestResult {
    expect_clean("#[cfg_attr(unix, derive(Debug), doc(alias = \"allow(x)\"))]\nstruct S;\n")?;
    expect_clean("#![cfg_attr(unix, deny(dead_code))]\nfn f() {}\n")?;
    expect_clean("#[cfg_attr(unix, should_panic(expected = \"x\"))]\nfn f() {}\n")
}

#[test]
fn comments_inside_an_attribute_do_not_hide_it() -> TestResult {
    expect_one("#[/* a */ allow /* b */ (dead_code)]\nfn f() {}\n", ALLOW, 1)?;
    expect_one("#![/* a */ expect(dead_code)]\nfn f() {}\n", CRATE_EXPECT, 1)?;
    expect_one("macro_rules! m { () => { #[/* a */ allow(dead_code)] fn f() {} }; }\n", ALLOW, 1)
}

#[test]
fn endless_ranges_and_always_true_patterns_are_unbounded_loops() -> TestResult {
    expect_one("fn f() {\n    for _ in 0.. {}\n}\n", LOOP, 2)?;
    expect_one("fn f() {\n    'a: for _ in (0u8..) { break 'a; }\n}\n", LOOP, 2)?;
    expect_one("fn f() {\n    while let _ = 1 {}\n}\n", LOOP, 2)?;
    expect_one("fn f(c: bool) {\n    while let true = c {}\n}\n", LOOP, 2)?;
    expect_one("macro_rules! m { () => {\n    for _ in 0.. {}\n}; }\n", LOOP, 2)
}

#[test]
fn bounded_for_loops_stay_clean() -> TestResult {
    expect_clean("fn f(n: usize) { for _ in 0..n {} for _ in 0..=n {} }\n")?;
    expect_clean("fn f(v: &[u8]) { for (_, _) in v.iter().zip(0..) {} }\n")?;
    expect_clean("fn f(v: &[u8]) { for _ in &v[1..] {} }\n")
}

#[test]
fn every_path_to_an_endless_iterator_is_flagged() -> TestResult {
    expect_one("use\tstd::iter::repeat /* c */ as\nr;\nfn f() { r(1); }\n", ITERATOR, 3)?;
    expect_one("use std as s;\nfn f() { s::iter::repeat(1); }\n", ITERATOR, 2)?;
    expect_one("use std as s;\nuse s::iter::repeat as r;\nfn f() { r(1); }\n", ITERATOR, 3)?;
    expect_one("fn f(v: I) { Iterator::cycle(v); }\n", ITERATOR, 1)?;
    expect_one("fn f(v: I) { <I as Iterator>::cycle(v); }\n", ITERATOR, 1)?;
    expect_one("fn f() { (std::iter::repeat)(1); }\n", ITERATOR, 1)
}

#[test]
fn own_names_that_look_like_endless_iterators_stay_clean() -> TestResult {
    expect_clean("fn f(w: Wheel) { Wheel::cycle(w); }\n")?;
    expect_clean("use my as s;\nfn f() { s::iter::repeat(1); }\n")
}

#[test]
fn every_spelling_of_a_self_call_is_recursion() -> TestResult {
    expect_one("fn f(n: u8) { (f)(n) }\n", RECURSION, 1)?;
    expect_one("fn f(n: u8) { self::f(n) }\n", RECURSION, 1)?;
    expect_one("struct X;\nimpl X { fn f() { X::f() } }\n", RECURSION, 2)?;
    expect_one("struct X;\nimpl X { fn f(&self) { (self).f() } }\n", RECURSION, 2)?;
    expect_one("struct X;\nimpl X { fn f() { (Self::f)() } }\n", RECURSION, 2)
}

#[test]
fn calls_to_another_function_of_the_same_name_stay_clean() -> TestResult {
    expect_clean("struct X;\nimpl X { fn f(&self) { self::f() } }\nfn f() {}\n")?;
    expect_clean("struct X;\nimpl X { fn f() { Y::f() } }\n")?;
    expect_clean("struct X;\nimpl From<u8> for X { fn from(n: u8) -> X { X::from(y(n)) } }\n")
}

#[test]
fn deep_nesting_in_a_constant_is_flagged() -> TestResult {
    let body = "{ if A { if B { if C { 1 } else { 2 } } else { 3 } } else { 4 } }";
    expect_one(&format!("const X: u8 = {body};\n"), NESTING, 1)?;
    expect_one(&format!("static X: u8 = {body};\n"), NESTING, 1)?;
    expect_clean("const X: u8 = { if A { 1 } else { 2 } };\n")
}

#[test]
fn renamed_print_macros_are_flagged() -> TestResult {
    expect_one("use std::println as say;\nfn f() { say!(\"x\"); }\n", PRINT_STDOUT, 1)?;
    expect_one("use std::{eprint as say};\nfn f() { say!(\"x\"); }\n", PRINT_STDERR, 1)?;
    expect_clean("use my::println as say;\nfn f() { say(); }\n")
}

#[test]
fn unwrap_or_as_a_value_or_macro_argument_is_flagged() -> TestResult {
    expect_one("fn f(v: V) -> W { v.map(Option::unwrap_or_default) }\n", UNWRAP_OR, 1)?;
    expect_one("fn f(x: Option<i32>) { drop(vec![x.unwrap_or(1)]); }\n", UNWRAP_OR, 1)?;
    expect_one("fn f(x: Option<i32>) { assert_eq!(x.unwrap_or(1), 1); }\n", UNWRAP_OR, 1)?;
    expect_clean("#[test]\nfn f() { drop(vec![x.unwrap_or(1)]); }\n")
}

#[test]
fn renamed_text_errors_are_flagged() -> TestResult {
    expect_one("type E = String;\nfn f() -> Result<(), E> { Ok(()) }\n", RESULT_STRING, 2)?;
    expect_one(
        "use std::string::String as E;\nfn f() -> Result<(), E> { Ok(()) }\n",
        RESULT_STRING,
        2,
    )?;
    expect_one("fn f() -> Result<(), std::/* c */string::String> { Ok(()) }\n", RESULT_STRING, 1)?;
    expect_clean("type E = MyError;\nfn f() -> Result<(), E> { Ok(()) }\n")
}

#[test]
fn qualified_macros_do_not_hide_a_generated_include() -> TestResult {
    expect_one("std::include!(::core::concat!(std::env!(\"OUT_DIR\"), \"/x.rs\"));\n", INCLUDE, 1)?;
    expect_one("include!(/* c */ concat!(env!(\"OUT_DIR\",), \"/x.rs\"));\n", INCLUDE, 1)?;
    expect_one("include!(concat!(env!(concat!(\"OUT\", \"_DIR\")), \"/x.rs\"));\n", INCLUDE, 1)?;
    expect_clean("include!(\"x.rs\");\n")?;
    expect_clean("fn f() { my::include(\"OUT_DIR\"); }\n")
}

#[test]
fn an_attribute_or_a_group_does_not_hide_a_core_import() -> TestResult {
    expect_core("#[cfg(unix)] use std::fs;\n", &[(CORE_FS, 1)])?;
    expect_core("#[cfg(unix)] pub(crate) use std::fs;\n", &[(CORE_FS, 1)])?;
    expect_core("use {std::fs};\n", &[(CORE_FS, 1)])?;
    expect_core("use ::{std::fs, std::process};\n", &[(CORE_FS, 1), (CORE_PROCESS, 1)])?;
    expect_core("use {{std::{{env}}}};\n", &[(CORE_FS, 1)])?;
    expect_core("use {::std::fs};\n", &[(CORE_FS, 1)])?;
    expect_core("use {tokio as t};\nfn f() { t::x(); }\n", &[(CORE_INFRA, 2)])
}

#[test]
fn a_renamed_standard_library_does_not_hide_a_core_effect() -> TestResult {
    expect_core("use std as s;\nfn f() { s::fs::read(\"x\"); }\n", &[(CORE_FS, 2)])?;
    expect_core("use std as s;\nuse s::env as e;\n", &[(CORE_FS, 2)])?;
    expect_core("use std::{self as s};\nfn f() { s::process::exit(1); }\n", &[(CORE_PROCESS, 2)])?;
    expect_core(
        "use std as s;\nuse s::time;\nfn f() { time::Instant::now(); }\n",
        &[(CORE_TIME, 3)],
    )?;
    expect_core("extern crate std as s;\nfn f() { s::thread::spawn(g); }\n", &[(CORE_STATE, 2)])?;
    expect_core("use std::sync;\nstatic M: sync::Mutex<u8> = x();\n", &[(CORE_STATE, 2)])?;
    expect_core("fn f(c: &core::cell::RefCell<u8>) {}\n", &[(CORE_STATE, 1)])
}

#[test]
fn a_glob_import_does_not_hide_a_core_effect() -> TestResult {
    let glob = (WILDCARD, 1);
    expect_core("use std::{fs::*};\n", &[glob, (CORE_FS, 1)])?;
    expect_core("use std::*;\nfn f() { fs::read(\"x\"); }\n", &[glob, (CORE_FS, 2)])?;
    expect_core("use std::sync::*;\nstatic M: Mutex<u8> = x();\n", &[glob, (CORE_STATE, 2)])?;
    expect_core("use std::time::*;\nfn f() { Instant::now(); }\n", &[glob, (CORE_TIME, 2)])?;
    expect_core("use std::time::*;\nfn f(d: Duration) {}\n", &[glob])
}

#[test]
fn unrelated_modules_in_core_stay_clean() -> TestResult {
    expect_core("use my as s;\nfn f() { s::fs::read(\"x\"); }\n", &[])?;
    expect_core("#[derive(Debug)] struct S;\nuse {std::fmt, std::collections::BTreeMap};\n", &[])?;
    expect_core("use std as s;\nfn f(v: s::vec::Vec<u8>) {}\n", &[])
}
