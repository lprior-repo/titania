use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::Command,
};

const FIXTURE_FUNCTIONAL_SURFACE: &str = r#"
pub fn checked_methods(value: Option<i32>, result: Result<i32, i32>) -> i32 {
    let first = value.unwrap();
    let second = result.expect("typed error required");
    let third = value.unwrap_or(1);
    let fourth = value.unwrap_or_else(|| 2);
    let fifth = Option::<i32>::None.unwrap_or_default();
    first + second + third + fourth + fifth
}
"#;

const FIXTURE_BOUNDED_FOR_WITH_QUESTION: &str = r#"
pub fn total(items: &[i32]) -> Result<i32, &'static str> {
    let mut sum = 0;
    for value in items {
        sum += process(*value)?;
    }
    Ok(sum)
}

fn process(value: i32) -> Result<i32, &'static str> {
    if value < 0 {
        return Err("negative input");
    }
    Ok(value)
}
"#;

const FIXTURE_UNBOUNDED_LOOP_SURFACE: &str = r#"
pub fn retry_until_ready(mut attempts: u32) -> u32 {
    loop {
        if attempts == 0 {
            break attempts;
        }
        attempts -= 1;
    }
}
"#;

const FIXTURE_UNBOUNDED_WHILE_SURFACE: &str = r#"
pub fn spin_while_busy(mut total: i32) -> i32 {
    while total < 2 {
        total += 1;
    }
    total
}
"#;

const FIXTURE_WHILE_LET_SURFACE: &str = r#"
pub fn drain(items: &mut Vec<i32>) -> i32 {
    let mut sum = 0;
    while let Some(value) = items.pop() {
        sum += value;
    }
    sum
}
"#;

const FIXTURE_UNBOUNDED_ITERATOR_SURFACE: &str = r#"
pub fn repeat_forever() -> impl Iterator<Item = u32> {
    std::iter::repeat(1u32)
}

pub fn cycle_forever(items: Vec<u32>) -> impl Iterator<Item = u32> {
    items.into_iter().cycle()
}
"#;

const FIXTURE_BOUNDED_ITERATOR_SURFACE: &str = r#"
pub fn bounded_retry(max: u64) -> Vec<u64> {
    (0..max).collect()
}

pub fn bounded_pipeline(items: &[i32]) -> Vec<i32> {
    items.iter().map(|value| value + 1).collect()
}
"#;

const FIXTURE_PANIC_SURFACE: &str = r#"
pub fn panic_surface(flag: bool) {
    assert!(flag);
    assert_eq!(1, 1);
    assert_ne!(1, 2);
    dbg!(flag);
    if flag {
        panic!("typed error required");
    }
    if !flag {
        todo!("finish this branch");
    }
    if flag == !flag {
        unimplemented!("finish this branch");
    }
    if flag && !flag {
        unreachable!("type model required");
    }
}
"#;

const FIXTURE_STRINGS_AND_COMMENTS: &str = r#"
pub fn inert_text() -> &'static str {
    // unwrap() panic! for while loop assert_eq! dbg!
    "expect() unwrap_or_default() todo! unimplemented! unreachable!"
}
"#;

const FIXTURE_CUSTOM_SAME_NAME_METHOD: &str = r#"
pub struct Token(i32);

impl Token {
    pub fn unwrap(self) -> i32 {
        self.0
    }

    pub fn expect(self, _message: &str) -> i32 {
        self.0
    }
}

pub fn redeem(first: Token, second: Token) -> i32 {
    first.unwrap() + second.expect("not a panic path")
}
"#;

const FIXTURE_MACRO_EXPANDED_UNWRAP: &str = r#"
macro_rules! take_it {
    ($value:expr) => {
        $value.unwrap()
    };
}

pub fn redeem_macro(value: Option<i32>) -> i32 {
    take_it!(value)
}
"#;

const FIXTURE_UFCS_UNWRAP: &str = r#"
pub fn redeem_ufcs(value: Option<i32>) -> i32 {
    Option::unwrap(value)
}
"#;

const FIXTURE_ALIAS_UNWRAP: &str = r#"
use std::option::Option as Maybe;

pub fn redeem_alias(value: Maybe<i32>) -> i32 {
    Maybe::unwrap(value)
}
"#;

const FIXTURE_CFG_TEST_MODULE: &str = r#"
#[cfg(test)]
mod tests {
    #[test]
    fn test_policy_surface_is_test_only() {
        assert_eq!(1, 1);
        assert_ne!(1, 2);
        assert!(true);
        dbg!(1);
        for value in 0..1 {
            assert_eq!(value, 0);
        }
        while false {}
        loop {
            break;
        }
    }
}

pub fn production_code() -> i32 {
    1
}
"#;

const FIXTURE_OK_DIRECT: &str = r#"
pub fn erase_direct(result: Result<i32, i32>) -> Option<i32> {
    result.ok()
}
"#;

const FIXTURE_OK_PATHS: &str = r#"
use std::result::Result as Fallible;

pub fn erase_paths(
    a: Result<i32, i32>,
    b: Result<i32, i32>,
    c: Result<i32, i32>,
) -> (Option<i32>, Option<i32>, Option<i32>) {
    (Result::ok(a), <Result<i32, i32>>::ok(b), Fallible::ok(c))
}
"#;

const FIXTURE_OK_VALUES: &str = r#"
pub fn erase_values(values: Vec<Result<i32, i32>>) -> Vec<i32> {
    values.into_iter().filter_map(Result::ok).collect()
}

pub fn erase_letbound(result: Result<i32, i32>) -> Option<i32> {
    let erase = Result::ok;
    erase(result)
}
"#;

const FIXTURE_CUSTOM_OK_AND_OK_OR: &str = r#"
pub struct Token(i32);

impl Token {
    pub fn ok(self) -> i32 {
        self.0
    }
}

pub fn keep(token: Token, value: Option<i32>) -> (i32, Result<i32, i32>, Result<i32, i32>) {
    (token.ok(), value.ok_or(-1), value.ok_or_else(|| -2))
}
"#;

const FIXTURE_EXHAUSTIVE: &str = r#"
pub fn settle(result: Result<i32, i32>) -> i32 {
    match result {
        Ok(v) => v,
        Err(e) => e,
    }
}

pub fn carry(result: Result<i32, i32>) -> Result<i32, i32> {
    result.map_err(|e| e)
}

pub fn pass(result: Result<i32, i32>) -> Result<i32, i32> {
    let value = result?;
    Ok(value)
}
"#;

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .map(std::path::Path::to_path_buf)
        .expect("titania-dylint crate must live under <workspace>/crates/titania-dylint")
}

fn cargo_dylint_list_output() -> std::process::Output {
    Command::new("cargo")
        .current_dir(workspace_root())
        .args(["dylint", "list", "--all"])
        .output()
        .expect("cargo-dylint must be installed and runnable")
}

fn dylint_library_path() -> PathBuf {
    let output = cargo_dylint_list_output();
    assert!(
        output.status.success(),
        "cargo dylint list --all must build and load libtitania_dylint before fixture runs:\n{}",
        combined_output(&output)
    );
    let workspace = workspace_root();
    let target_env = std::env::var_os("CARGO_TARGET_DIR");
    let target_dir = resolve_cargo_target_dir(&workspace, target_env.as_deref());
    find_titania_dylint_library(&target_dir.join("dylint").join("libraries"))
        .expect("cargo dylint must build libtitania_dylint into target/dylint/libraries")
}

fn resolve_cargo_target_dir(workspace: &Path, cargo_target_dir: Option<&OsStr>) -> PathBuf {
    let Some(value) = cargo_target_dir else {
        return workspace.join("target");
    };
    let target_dir = PathBuf::from(value);
    if target_dir.is_absolute() { target_dir } else { workspace.join(target_dir) }
}

fn find_titania_dylint_library(root: &Path) -> Option<PathBuf> {
    std::fs::read_dir(root).ok()?.filter_map(Result::ok).find_map(|entry| {
        let path = entry.path();
        if path.is_dir() {
            return find_titania_dylint_library(&path);
        }
        path.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                name.starts_with(
                    format!("{}titania_dylint@", std::env::consts::DLL_PREFIX).as_str(),
                ) && name.ends_with(std::env::consts::DLL_SUFFIX)
            })
            .then_some(path)
    })
}

fn run_dylint_on_fixture(test_name: &str, fixture_code: &str) -> std::process::Output {
    run_with_core(test_name, fixture_code, None)
}

fn run_with_core(test_name: &str, fixture_code: &str, core: Option<&str>) -> std::process::Output {
    run_in_package(test_name, "fixture", fixture_code, core)
}

fn run_in_package(
    test_name: &str,
    package: &str,
    fixture_code: &str,
    core: Option<&str>,
) -> std::process::Output {
    let root = std::env::temp_dir()
        .join(format!("titania_dylint_policy_{test_name}_{}", std::process::id()));
    let tmp_dir = root.join(package);
    let src_dir = tmp_dir.join("src");
    std::fs::create_dir_all(&src_dir).expect("create fixture src directory");
    std::fs::write(src_dir.join("lib.rs"), fixture_code).expect("write fixture source");
    if let Some(module) = core {
        std::fs::create_dir_all(src_dir.join("core")).expect("create core directory");
        std::fs::write(src_dir.join("core/mod.rs"), module).expect("write external core module");
    }
    let manifest = tmp_dir.join("Cargo.toml");
    std::fs::write(
        &manifest,
        r#"[package]
name = "fixture"
version = "0.0.0"
edition = "2021"

[lib]
path = "src/lib.rs"
"#,
    )
    .expect("write fixture manifest");

    let output = Command::new("cargo")
        .current_dir(workspace_root())
        .arg("dylint")
        .arg("--lib-path")
        .arg(dylint_library_path())
        .arg("--manifest-path")
        .arg(&manifest)
        .env("CARGO_TARGET_DIR", tmp_dir.join("target"))
        .output()
        .expect("cargo-dylint must run against fixture manifest");

    drop(std::fs::remove_dir_all(&root));
    output
}

fn combined_output(output: &std::process::Output) -> String {
    format!(
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn output_contains(output: &std::process::Output, needle: &str) -> bool {
    String::from_utf8_lossy(&output.stdout).contains(needle)
        || String::from_utf8_lossy(&output.stderr).contains(needle)
}

fn assert_dylint_rejects(output: &std::process::Output, rule: &str, context: &str) {
    assert!(
        !output.status.success(),
        "cargo dylint must reject {context}:\n{}",
        combined_output(output)
    );
    assert!(
        output_contains(output, rule),
        "cargo dylint must emit {rule} for {context}:\n{}",
        combined_output(output)
    );
}

#[test]
fn policy_surface_lints_are_registered_by_cargo_dylint() {
    let output = cargo_dylint_list_output();
    assert!(
        output.status.success(),
        "cargo dylint list --all must load the Titania library:\n{}",
        combined_output(&output)
    );
    [
        "FUNC_UNWRAP_USED",
        "FUNC_EXPECT_USED",
        "FUNC_UNWRAP_OR",
        "BOUNDED_EXECUTION_UNBOUNDED_LOOP",
        "BOUNDED_EXECUTION_UNBOUNDED_ITERATOR",
        "HOLZMAN_PANIC_PANIC",
        "HOLZMAN_PANIC_ASSERT",
        "HOLZMAN_PANIC_ASSERT_EQ",
        "HOLZMAN_PANIC_ASSERT_NE",
        "HOLZMAN_PANIC_TODO",
        "HOLZMAN_PANIC_UNIMPLEMENTED",
        "HOLZMAN_PANIC_UNREACHABLE",
        "HOLZMAN_PANIC_DBG",
        "TIGERSTYLE_ASSERTION_DENSITY",
        "TIGERSTYLE_CONST_INVARIANT",
        "TIGERSTYLE_NONDETERMINISM",
        "TIGERSTYLE_COMPOUND_ASSERT",
        "TIGERSTYLE_DEBUG_ASSERT",
        "TIGERSTYLE_DEFAULTS",
        "TIGERSTYLE_RECURSION",
        "TIGERSTYLE_UNBOUNDED_ITERATION",
        "TIGERSTYLE_RUNTIME_ALLOCATION",
        "TIGERSTYLE_NATIVE_WIDTH_FIELD",
        "FUNC_RESULT_OK",
    ]
    .iter()
    .for_each(|rule| {
        assert!(
            output_contains(&output, rule),
            "registered lint list must include {rule}:\n{}",
            combined_output(&output)
        );
    });
}

#[test]
fn tigerstyle_detects_missing_invariants_in_external_core_modules() {
    let module = r#"
pub const MAX_ROWS: usize = 10;
pub fn bounded(n: usize) -> usize {
    let a = n.min(MAX_ROWS);
    let b = a / 2;
    let c = b + 1;
    fn unrelated(x: usize) {
        debug_assert!(x > 0);
        debug_assert!(x <= MAX_ROWS);
    }
    unrelated(c);
    debug_assert!(c > 0);
    c
}
"#;
    let output = run_with_core("tiger_negative", "pub mod core;", Some(module));
    assert_dylint_rejects(&output, "TIGERSTYLE_ASSERTION_DENSITY", "debug-only assertion");
    assert_dylint_rejects(&output, "0/2 assertions", "nested function does not contribute");
    assert_dylint_rejects(&output, "TIGERSTYLE_CONST_INVARIANT", "unbounded constant");
}

#[test]
fn tigerstyle_counts_assertions_before_expansion_and_respects_module_boundaries() {
    let module = r#"
pub const MAX_ROWS: usize = 10;
const _: () = assert!(MAX_ROWS >= 2);
pub struct Rows;
impl Rows {
    pub fn bounded(n: usize) -> Result<usize, usize> {
        if n > MAX_ROWS { return Err(n); }
        let a = n.min(MAX_ROWS);
        let b = a / 2;
        let c = b + 1;
        let result = c.min(MAX_ROWS);
        if result == 0 {
            return Err(result);
        }
        Ok(result)
    }
}
#[cfg(test)]
mod tests {
    const MAX_FIXTURES: usize = 4;
}
"#;
    let output = run_with_core(
        "tiger_positive",
        "pub const MAX_UNCHECKED: usize = 10; pub mod core;",
        Some(module),
    );
    assert!(output.status.success(), "{}", combined_output(&output));
}

#[test]
fn tigerstyle_distinguishes_direct_module_checks_from_local_and_deferred_assertions() {
    let source = r#"
pub const MAX_ROWS: usize = 20;
const _: fn() = || debug_assert!(MAX_ROWS > 0);
const _: () = debug_assert!(MAX_ROWS < 100);
pub fn bounded(n: usize) -> usize {
    const _: () = assert!(MAX_ROWS > 0);
    n.min(MAX_ROWS)
}
"#;
    let output = run_in_package("tiger_flow", "fixture-flow", source, None);
    assert_dylint_rejects(&output, "TIGERSTYLE_CONST_INVARIANT", "non-module or deferred checks");
    assert_dylint_rejects(&output, "MAX_ROWS", "the unchecked module limit");
}

#[test]
fn tigerstyle_does_not_treat_local_limits_as_module_constants() {
    let module = r#"
pub fn bounded(n: usize) -> usize {
    const MAX_ROWS: usize = 10;
    n.min(MAX_ROWS)
}
"#;
    let output = run_with_core("tiger_local", "pub mod core;", Some(module));
    assert!(output.status.success(), "{}", combined_output(&output));
}

#[test]
fn tigerstyle_counts_only_the_enclosing_trait_methods_own_checks() {
    let module = r#"
pub trait Normalize {
    fn bounded(&self, n: usize) -> usize {
        let a = n.min(10);
        let deferred = || debug_assert!(n < 20);
        let future = async { debug_assert!(a == 2); };
        #[cfg(test)]
        debug_assert!(n == a);
        let b = a.saturating_add(1);
        debug_assert!(b > a);
        let _unused = (deferred, future);
        b
    }
}
"#;
    let output = run_with_core("tiger_deferred", "pub mod core;", Some(module));
    assert_dylint_rejects(&output, "TIGERSTYLE_ASSERTION_DENSITY", "trait method");
    assert_dylint_rejects(&output, "0/2 assertions", "deferred and test-only assertions");
}

#[test]
fn tigerstyle_debug_checks_and_ok_returns_cannot_substitute_for_release_guards() {
    let module = r#"
pub fn checked(n: usize) -> Result<usize, usize> {
    if n > 10 { return Err(n); }
    const _: () = assert!(usize::BITS >= 16);
    #[cfg(debug_assertions)]
    if n == 9 { return Err(n); }
    debug_assert!(n <= 10);
    debug_assert_ne!(n, 0);
    if n == 0 { return Ok(0); }
    let a = n.min(9);
    let b = a.saturating_add(1);
    let c = b.min(9);
    Ok(c)
}
"#;
    let output = run_with_core("tiger_debug_only", "pub mod core;", Some(module));
    assert_dylint_rejects(&output, "1/2 assertions", "only the typed guard is live");
}

#[test]
fn tigerstyle_does_not_accept_a_child_modules_invariant_or_suppressions() {
    let module = r#"
pub const MAX_UNITS: usize = 8;
mod inner {
    const _: () = assert!(super::MAX_UNITS > 0);
}
"#;
    let output = run_with_core("tiger_child", "pub mod core;", Some(module));
    assert_dylint_rejects(&output, "TIGERSTYLE_CONST_INVARIANT", "child module credit");
    for lint in ["tigerstyle_assertion_density", "tigerstyle_const_invariant"] {
        let source = format!("#![allow({lint})]\npub fn f() {{}}");
        let weakened = run_dylint_on_fixture(lint, &source);
        assert_dylint_rejects(&weakened, "BYPASS_REQUIRED_LINT_WEAKENING", lint);
    }
}

#[test]
fn tigerstyle_rejects_private_and_generated_suppressions() {
    let cases = [
        ("expect", "#[expect(tigerstyle_defaults)] fn f() -> u8 { Default::default() }"),
        (
            "conditional",
            "#[cfg_attr(all(), expect(tigerstyle_defaults))] fn f() -> u8 { Default::default() }",
        ),
        (
            "generated",
            "macro_rules! hide { () => { #[allow(tigerstyle_defaults)] fn f() -> u8 { Default::default() } } } hide!();",
        ),
    ];
    for (name, module) in cases {
        let output = run_with_core(name, "pub mod core;", Some(module));
        assert_dylint_rejects(&output, "BYPASS_REQUIRED_LINT_WEAKENING", name);
    }
}

#[test]
fn functional_surface_detects_unwrap_expect_and_unwrap_or_defaults() {
    let output = run_dylint_on_fixture("functional_surface", FIXTURE_FUNCTIONAL_SURFACE);
    assert_dylint_rejects(&output, "FUNC_UNWRAP_USED", "unwrap method calls");
    assert_dylint_rejects(&output, "FUNC_EXPECT_USED", "expect method calls");
    assert_dylint_rejects(&output, "FUNC_UNWRAP_OR", "unwrap_or default methods");
}

#[test]
fn bounded_execution_permits_finite_for_with_question() {
    let output = run_dylint_on_fixture("bounded_for_question", FIXTURE_BOUNDED_FOR_WITH_QUESTION);
    assert!(
        output.status.success(),
        "bounded for over finite input with ? must pass:\n{}",
        combined_output(&output)
    );
}

#[test]
fn bounded_execution_rejects_unbounded_loop() {
    let output = run_dylint_on_fixture("unbounded_loop", FIXTURE_UNBOUNDED_LOOP_SURFACE);
    assert_dylint_rejects(&output, "BOUNDED_EXECUTION_UNBOUNDED_LOOP", "loop blocks");
}

#[test]
fn bounded_execution_rejects_condition_while() {
    let output = run_dylint_on_fixture("unbounded_while", FIXTURE_UNBOUNDED_WHILE_SURFACE);
    assert_dylint_rejects(&output, "BOUNDED_EXECUTION_UNBOUNDED_LOOP", "condition while loops");
}

#[test]
fn bounded_execution_permits_while_let() {
    let output = run_dylint_on_fixture("while_let", FIXTURE_WHILE_LET_SURFACE);
    assert!(
        output.status.success(),
        "while let (bounded by Option exhaustion) must pass:\n{}",
        combined_output(&output)
    );
}

#[test]
fn bounded_execution_rejects_unbounded_iterators() {
    let output = run_dylint_on_fixture("unbounded_iter", FIXTURE_UNBOUNDED_ITERATOR_SURFACE);
    assert_dylint_rejects(&output, "BOUNDED_EXECUTION_UNBOUNDED_ITERATOR", "repeat/cycle sources");
}

#[test]
fn bounded_execution_permits_finite_iterators() {
    let output = run_dylint_on_fixture("bounded_iter", FIXTURE_BOUNDED_ITERATOR_SURFACE);
    assert!(
        output.status.success(),
        "finite ranges and maps must pass:\n{}",
        combined_output(&output)
    );
}

#[test]
fn panic_surface_detects_panic_macros() {
    let output = run_dylint_on_fixture("panic_surface", FIXTURE_PANIC_SURFACE);
    assert_dylint_rejects(&output, "HOLZMAN_PANIC_PANIC", "panic macros");
    assert_dylint_rejects(&output, "HOLZMAN_PANIC_ASSERT", "assert macros");
    assert_dylint_rejects(&output, "HOLZMAN_PANIC_ASSERT_EQ", "assert_eq macros");
    assert_dylint_rejects(&output, "HOLZMAN_PANIC_ASSERT_NE", "assert_ne macros");
    assert_dylint_rejects(&output, "HOLZMAN_PANIC_TODO", "todo macros");
    assert_dylint_rejects(&output, "HOLZMAN_PANIC_UNIMPLEMENTED", "unimplemented macros");
    assert_dylint_rejects(&output, "HOLZMAN_PANIC_UNREACHABLE", "unreachable macros");
    assert_dylint_rejects(&output, "HOLZMAN_PANIC_DBG", "dbg macros");
}

#[test]
fn policy_surface_ignores_strings_and_comments() {
    let output = run_dylint_on_fixture("strings_and_comments", FIXTURE_STRINGS_AND_COMMENTS);
    assert!(
        output.status.success(),
        "strings and comments must not trigger Dylint policy rules:\n{}",
        combined_output(&output)
    );
}

#[test]
fn functional_surface_ignores_unrelated_custom_methods() {
    let output = run_dylint_on_fixture("custom_same_name", FIXTURE_CUSTOM_SAME_NAME_METHOD);
    assert!(
        output.status.success(),
        "custom same-name methods must not trigger resolved-identity rules:\n{}",
        combined_output(&output)
    );
}

#[test]
fn functional_surface_detects_macro_expanded_unwrap() {
    let output = run_dylint_on_fixture("macro_expanded", FIXTURE_MACRO_EXPANDED_UNWRAP);
    assert_dylint_rejects(&output, "FUNC_UNWRAP_USED", "macro-expanded unwrap calls");
}

#[test]
fn functional_surface_detects_ufcs_unwrap() {
    let output = run_dylint_on_fixture("ufcs", FIXTURE_UFCS_UNWRAP);
    assert_dylint_rejects(&output, "FUNC_UNWRAP_USED", "UFCS unwrap calls");
}

#[test]
fn functional_surface_detects_aliased_unwrap() {
    let output = run_dylint_on_fixture("alias", FIXTURE_ALIAS_UNWRAP);
    assert_dylint_rejects(&output, "FUNC_UNWRAP_USED", "aliased unwrap calls");
}

#[test]
fn policy_surface_ignores_cfg_test_modules() {
    let output = run_dylint_on_fixture("cfg_test_module", FIXTURE_CFG_TEST_MODULE);
    assert!(
        output.status.success(),
        "cfg(test) modules must not trigger production Dylint policy rules:\n{}",
        combined_output(&output)
    );
}

#[test]
fn functional_surface_rejects_direct_ok_erasure() {
    let output = run_dylint_on_fixture("direct_ok_erasure", FIXTURE_OK_DIRECT);
    assert_dylint_rejects(&output, "FUNC_RESULT_OK", "direct .ok() erasure");
}

#[test]
fn functional_surface_rejects_ok_path_forms() {
    let output = run_dylint_on_fixture("ok_path_forms", FIXTURE_OK_PATHS);
    assert_dylint_rejects(&output, "FUNC_RESULT_OK", "UFCS Result::ok path call");
    assert_dylint_rejects(
        &output,
        "FUNC_RESULT_OK",
        "fully-qualified <Result<i32, i32>>::ok path call",
    );
    assert_dylint_rejects(&output, "FUNC_RESULT_OK", "renamed-import Fallible::ok path call");
}

#[test]
fn functional_surface_rejects_ok_value_forms() {
    let output = run_dylint_on_fixture("ok_value_forms", FIXTURE_OK_VALUES);
    assert_dylint_rejects(&output, "FUNC_RESULT_OK", "bare-path ok values");
    assert_eq!(
        combined_output(&output).matches("FUNC_RESULT_OK").count(),
        2,
        "bare-path ok values must emit exactly one FUNC_RESULT_OK per site (2 sites):\n{}",
        combined_output(&output)
    );
}

#[test]
fn functional_surface_accepts_custom_ok_and_ok_or() {
    let output = run_dylint_on_fixture("custom_ok_and_ok_or", FIXTURE_CUSTOM_OK_AND_OK_OR);
    assert!(
        output.status.success(),
        "custom ok and ok_or forms must exit 0:\n{}",
        combined_output(&output)
    );
    assert!(
        !output_contains(&output, "FUNC_RESULT_OK"),
        "custom ok and ok_or forms must not emit FUNC_RESULT_OK:\n{}",
        combined_output(&output)
    );
}

#[test]
fn functional_surface_accepts_exhaustive_disposition() {
    let output = run_dylint_on_fixture("exhaustive_disposition", FIXTURE_EXHAUSTIVE);
    assert!(
        output.status.success(),
        "exhaustive disposition must exit 0:\n{}",
        combined_output(&output)
    );
    assert!(
        !output_contains(&output, "FUNC_RESULT_OK"),
        "exhaustive disposition must not emit FUNC_RESULT_OK:\n{}",
        combined_output(&output)
    );
}

#[test]
fn tigerstyle_rejects_resolved_std_effects_in_core() {
    let core = r#"
use std::time::{Instant as Clock, SystemTime};
use std::collections::{HashMap as Index, HashSet};
pub fn clock() -> Clock { Clock::now() }
pub fn timestamp() -> SystemTime { SystemTime::now() }
pub fn make() -> Index<u8, u8> { Index::new() }
pub fn tags() -> HashSet<u8> { HashSet::with_capacity(4) }
pub fn run() { let _worker = std::thread::spawn(|| ()); }
"#;
    let output = run_with_core("tiger_effects", "pub mod core;", Some(core));
    for name in [
        "Instant::now",
        "SystemTime::now",
        "HashMap::<K, V>::new",
        "HashSet::<T>::with_capacity",
        "thread::spawn",
    ] {
        assert_dylint_rejects(&output, &format!("{name}` in deterministic core"), name);
    }
}

#[test]
fn tigerstyle_allows_injected_time_custom_names_and_shell_effects() {
    let core = r#"
pub struct Clock;
impl Clock { pub fn now() -> u64 { 42 } }
pub fn tick() -> u64 { Clock::now() }
pub fn elapsed(time: std::time::Instant) -> std::time::Instant { time }
#[cfg(test)]
mod tests { pub fn now() -> std::time::Instant { std::time::Instant::now() } }
"#;
    let output = run_with_core(
        "tiger_shell",
        "pub mod core; pub fn now() -> std::time::Instant { std::time::Instant::now() }",
        Some(core),
    );
    assert!(output.status.success(), "{}", combined_output(&output));
}

#[test]
fn tiger_alloc_rejects_only_the_forbidden_core_surface() {
    let valid =
        run_with_core("alloc_pass", "pub mod core;", Some(include_str!("cases/alloc/pass.rs")));
    assert!(valid.status.success(), "{}", combined_output(&valid));
    let invalid =
        run_with_core("alloc_fail", "pub mod core;", Some(include_str!("cases/alloc/fail.rs")));
    assert_dylint_rejects(&invalid, "TIGERSTYLE_RUNTIME_ALLOCATION", "alloc in core");
}

#[test]
fn tiger_asserts_rejects_only_the_forbidden_core_surface() {
    let valid =
        run_with_core("asserts_pass", "pub mod core;", Some(include_str!("cases/asserts/pass.rs")));
    assert!(valid.status.success(), "{}", combined_output(&valid));
    let invalid =
        run_with_core("asserts_fail", "pub mod core;", Some(include_str!("cases/asserts/fail.rs")));
    assert_dylint_rejects(&invalid, "TIGERSTYLE_COMPOUND_ASSERT", "asserts in core");
    assert_dylint_rejects(&invalid, "TIGERSTYLE_DEBUG_ASSERT", "asserts in core");
}

#[test]
fn tiger_bounds_rejects_only_the_forbidden_core_surface() {
    let valid =
        run_with_core("bounds_pass", "pub mod core;", Some(include_str!("cases/bounds/pass.rs")));
    assert!(valid.status.success(), "{}", combined_output(&valid));
    let invalid =
        run_with_core("bounds_fail", "pub mod core;", Some(include_str!("cases/bounds/fail.rs")));
    assert_dylint_rejects(&invalid, "TIGERSTYLE_UNBOUNDED_ITERATION", "bounds in core");
}

#[test]
fn tiger_defaults_rejects_only_the_forbidden_core_surface() {
    let valid = run_with_core(
        "defaults_pass",
        "pub mod core;",
        Some(include_str!("cases/defaults/pass.rs")),
    );
    assert!(valid.status.success(), "{}", combined_output(&valid));
    let invalid = run_with_core(
        "defaults_fail",
        "pub mod core;",
        Some(include_str!("cases/defaults/fail.rs")),
    );
    assert_dylint_rejects(&invalid, "TIGERSTYLE_DEFAULTS", "defaults in core");
}

#[test]
fn tiger_recursion_rejects_only_the_forbidden_core_surface() {
    let valid = run_with_core(
        "recursion_pass",
        "pub mod core;",
        Some(include_str!("cases/recursion/pass.rs")),
    );
    assert!(valid.status.success(), "{}", combined_output(&valid));
    let invalid = run_with_core(
        "recursion_fail",
        "pub mod core;",
        Some(include_str!("cases/recursion/fail.rs")),
    );
    assert_dylint_rejects(&invalid, "TIGERSTYLE_RECURSION", "recursion in core");
}

#[test]
fn tiger_types_rejects_only_the_forbidden_core_surface() {
    let valid =
        run_with_core("types_pass", "pub mod core;", Some(include_str!("cases/types/pass.rs")));
    assert!(valid.status.success(), "{}", combined_output(&valid));
    let invalid =
        run_with_core("types_fail", "pub mod core;", Some(include_str!("cases/types/fail.rs")));
    assert_dylint_rejects(&invalid, "TIGERSTYLE_NATIVE_WIDTH_FIELD", "types in core");
}

#[test]
fn resource_bounds_follow_real_calls_and_distinguish_fixed_storage() {
    let accepted = r#"
pub fn fixed(buf: &mut [u8; 16], seed: u8) { buf.fill(seed); }
pub fn bounded() { let _pair = std::sync::mpsc::sync_channel::<u8>(4); }
pub struct Local;
impl Local { fn push(&mut self, _: u8) {} }
pub fn local(x: &mut Local) { x.push(1); }
pub fn apply(x: u8) -> u8 { let plus = |a: u8| a.saturating_add(1); plus(x) }
"#;
    let output = run_with_core("fixed_storage", "pub mod core;", Some(accepted));
    assert!(output.status.success(), "{}", combined_output(&output));
    for (name, source, rule) in [
        (
            "channel",
            "use std::sync::mpsc::channel as open; pub fn f() { let _pair = open::<u8>(); }",
            "TIGERSTYLE_UNBOUNDED_CHANNEL",
        ),
        ("grow", "pub fn f(xs: &mut Vec<u8>) { xs.push(1); }", "TIGERSTYLE_RUNTIME_ALLOCATION"),
        (
            "extend",
            "pub fn f(xs: &mut Vec<u8>) { xs.extend([1,2]); }",
            "TIGERSTYLE_RUNTIME_ALLOCATION",
        ),
        (
            "grow_text",
            "pub fn f(xs: &mut String) { String::push_str(xs, \"x\"); }",
            "TIGERSTYLE_RUNTIME_ALLOCATION",
        ),
        (
            "grow_map",
            "pub fn f(m: &mut std::collections::BTreeMap<u8,u8>) { let _old = m.insert(0,1); }",
            "TIGERSTYLE_RUNTIME_ALLOCATION",
        ),
        ("opaque", "pub fn f(cb: fn(u8) -> u8, n: u8) -> u8 { cb(n) }", "TIGERSTYLE_INDIRECT_CALL"),
        (
            "virtual",
            "pub trait T { fn run(&self); } pub fn f(x: &dyn T) { x.run(); }",
            "TIGERSTYLE_INDIRECT_CALL",
        ),
        (
            "closure_cycle",
            "pub fn f(n: u8) -> bool { let g = |x| f(x); n == 0 || g(n - 1) }",
            "TIGERSTYLE_RECURSION",
        ),
    ] {
        let output = run_with_core(name, "pub mod core;", Some(source));
        assert_dylint_rejects(&output, rule, name);
    }
}

#[test]
fn duplicate_and_constant_return_guards_do_not_pad_assertion_density() {
    let module = r#"
pub fn check(n: u32) -> Result<u32, u32> {
    if n > 100 { return Err(n); }
    if (n > 100) { return Err(1); }
    if false { return Err(2); }
    if n != n { return Err(3); }
    let a = n.min(100);
    let b = a.saturating_add(1);
    let c = b.min(101);
    Ok(c)
}
"#;
    let output = run_with_core("padded_guards", "pub mod core;", Some(module));
    assert_dylint_rejects(&output, "1/2 assertions", "single independent guard");
}
