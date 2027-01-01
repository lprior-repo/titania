use std::{
    path::{Path, PathBuf},
    process::Command,
};

const FIXTURE_ARC_MUTEX_FIELD: &str = r#"
use std::sync::{Arc, Mutex};

pub struct SharedState {
    pub data: Arc<Mutex<Vec<u8>>>,
}
"#;

const FIXTURE_ARC_MUTEX_NESTED_GENERIC: &str = r#"
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub struct Registry {
    pub slots: Option<Vec<HashMap<String, Arc<Mutex<u8>>>>>,
}
"#;

const FIXTURE_SIBLING_TYPE_ARGS_BOTH_HIT: &str = r#"
use std::error::Error;
use std::sync::{Arc, Mutex};

pub struct Outcome {
    pub value: Result<Arc<Mutex<u8>>, Box<dyn Error>>,
}
"#;

const FIXTURE_ARC_RWLOCK_SIGNATURE: &str = r#"
use std::sync::{Arc, RwLock};

pub fn inspect(shared: Arc<RwLock<String>>) -> usize {
    shared.read().map(|guard| guard.len()).unwrap_or_default()
}
"#;

const FIXTURE_ARC_MUTEX_LOCAL: &str = r#"
use std::sync::{Arc, Mutex};

pub fn allocate_shared() {
    let _handle = Arc::new(Mutex::new(0u32));
}
"#;

const FIXTURE_RC_REFCELL_FIELD: &str = r#"
use std::cell::RefCell;
use std::rc::Rc;

pub struct GraphNode {
    pub neighbors: Rc<RefCell<Vec<usize>>>,
}
"#;

const FIXTURE_RC_CELL_LOCAL: &str = r#"
use std::cell::Cell;
use std::rc::Rc;

pub fn counter() -> usize {
    let cell = Rc::new(Cell::new(1usize));
    cell.get()
}
"#;

const FIXTURE_CLONE_IN_FOR_LOOP: &str = r#"
pub fn duplicate_prefix(prefix: &String, count: usize) -> Vec<String> {
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        out.push(prefix.clone());
    }
    out
}
"#;

const FIXTURE_TO_OWNED_IN_WHILE_LOOP: &str = r#"
pub fn collect_owned(mut remaining: usize, label: &str) -> Vec<String> {
    let mut out = Vec::new();
    while remaining > 0 {
        out.push(label.to_owned());
        remaining -= 1;
    }
    out
}
"#;

const FIXTURE_CLONE_OUTSIDE_LOOP: &str = r#"
pub fn clone_once(name: &String) -> String {
    name.clone()
}
"#;

const FIXTURE_CLONE_ON_COPY_PRIMITIVE: &str = r#"
pub fn redundant_primitive_clone(value: u64) -> u64 {
    value.clone()
}
"#;

const FIXTURE_CLONE_ON_COPY_STRUCT: &str = r#"
#[derive(Copy, Clone)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

pub fn redundant_struct_clone(point: Point) -> Point {
    point.clone()
}
"#;

const FIXTURE_BOX_DYN_ERROR_SIGNATURE: &str = r#"
use std::error::Error;

pub fn load_config() -> Result<String, Box<dyn Error>> {
    Ok(String::from("ok"))
}
"#;

const FIXTURE_BOX_DYN_ERROR_SEND_SYNC_FIELD: &str = r#"
use std::error::Error;

pub struct FailureReport {
    pub cause: Box<dyn Error + Send + Sync>,
}
"#;

const FIXTURE_SILENT_RESULT_DROP: &str = r#"
fn fallible() -> Result<u32, &'static str> {
    Err("boom")
}

pub fn ignore_error() {
    let _ = fallible();
}
"#;

const FIXTURE_NON_RESULT_UNDERSCORE_ALLOWED: &str = r#"
fn pure_value() -> u32 {
    42
}

pub fn ignore_plain_value() {
    let _ = pure_value();
}
"#;

const FIXTURE_SELF_SUPPRESSED_ARC_MUTEX: &str = r#"
#![allow(ownership_arc_mutex)]

use std::sync::{Arc, Mutex};

pub struct SharedState {
    pub data: Arc<Mutex<Vec<u8>>>,
}
"#;

const FIXTURE_SELF_SUPPRESSED_TYPE_TOO_LARGE: &str = r#"
#![allow(ownership_type_too_large)]

pub fn kept() {}
"#;

const FIXTURE_CFG_TEST_EXEMPT: &str = r#"
pub fn clean_add(a: u32, b: u32) -> Option<u32> {
    a.checked_add(b)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::error::Error;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};

    fn fallible() -> Result<u32, &'static str> {
        Ok(1)
    }

    #[test]
    fn test_code_is_exempt() {
        let _shared: Arc<Mutex<u32>> = Arc::new(Mutex::new(1));
        let _cell: Rc<RefCell<u32>> = Rc::new(RefCell::new(1));
        let _err: Result<(), Box<dyn Error>> = Ok(());
        let _ = fallible();
        let x = 5u32;
        let _y = x.clone();
        let s = String::from("a");
        for _ in 0..2 {
            let _dup = s.clone();
        }
    }
}
"#;

const FIXTURE_CLEAN_IDIOMATIC_RUST: &str = r#"
#[derive(Debug, PartialEq, Eq)]
pub enum ParseError {
    Empty,
}

pub fn parse_first_word(input: &str) -> Result<&str, ParseError> {
    input.split_whitespace().next().ok_or(ParseError::Empty)
}

pub fn sum_lengths(items: &[&str]) -> usize {
    let mut total = 0usize;
    for item in items {
        total = total.saturating_add(item.len());
    }
    total
}
"#;

fn deep_alias_fixture(last_arg: &str) -> String {
    let aliases = (1..=12)
        .map(|level| format!("pub type T{level} = P<T{prev}, T{prev}>;\n", prev = level - 1))
        .collect::<String>();
    format!(
        "use std::sync::{{Arc, Mutex}};\n\npub struct P<A, B>(pub A, pub B);\n\npub type T0 = u8;\n{aliases}\npub struct S {{\n    pub x: P<T12, {last_arg}>,\n}}\n\npub fn keep_imports(_shared: Option<&Arc<u8>>, _lock: Option<&Mutex<u8>>) {{}}\n"
    )
}

fn wide_distinct_type_fixture() -> String {
    let params = (0..64).map(|index| format!("T{index}")).collect::<Vec<_>>();
    let fields = params.iter().map(|param| format!("pub {param}")).collect::<Vec<_>>().join(", ");
    let rows = (0..64)
        .map(|row| {
            let leaves = (0..64)
                .map(|column| format!("N<{}>", row * 64 + column))
                .collect::<Vec<_>>()
                .join(", ");
            format!("pub type R{row} = W<{leaves}>;\n")
        })
        .collect::<String>();
    let root_args = (0..64).map(|row| format!("R{row}")).collect::<Vec<_>>().join(", ");
    format!(
        "pub struct N<const I: usize>;\n\npub struct W<{}>({fields});\n\n{rows}\npub type Root = W<{root_args}>;\n\npub struct S {{\n    pub x: Root,\n}}\n",
        params.join(", ")
    )
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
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
    let target_dir = std::env::var("CARGO_TARGET_DIR")
        .ok()
        .map(PathBuf::from)
        .unwrap_or_else(|| workspace_root().join("target"));
    let target_dir =
        if target_dir.is_absolute() { target_dir } else { workspace_root().join(target_dir) };
    find_titania_dylint_library(&target_dir.join("dylint").join("libraries"))
        .expect("cargo dylint must build libtitania_dylint into target/dylint/libraries")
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
                name.strip_prefix(std::env::consts::DLL_PREFIX).is_some_and(|name| {
                    name.starts_with("titania_dylint@")
                        && name.ends_with(std::env::consts::DLL_SUFFIX)
                })
            })
            .then_some(path)
    })
}

fn run_dylint_on_fixture(test_name: &str, fixture_code: &str) -> std::process::Output {
    let tmp_dir =
        std::env::temp_dir().join(format!("titania_dylint_{test_name}_{}", std::process::id()));
    let src_dir = tmp_dir.join("src");
    std::fs::create_dir_all(&src_dir).expect("create fixture src directory");
    std::fs::write(src_dir.join("lib.rs"), fixture_code).expect("write fixture source");
    let manifest = tmp_dir.join("Cargo.toml");
    std::fs::write(
        &manifest,
        format!(
            "[package]\nname = \"fixture_{test_name}\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[lib]\npath = \"src/lib.rs\"\n"
        ),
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

    drop(std::fs::remove_dir_all(&tmp_dir));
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
fn ownership_and_ai_slop_lints_are_registered_by_cargo_dylint() {
    let output = cargo_dylint_list_output();
    assert!(
        output.status.success(),
        "cargo dylint list --all must succeed:\n{}",
        combined_output(&output)
    );
    for rule in [
        "OWNERSHIP_ARC_MUTEX",
        "OWNERSHIP_RC_REFCELL",
        "OWNERSHIP_CLONE_IN_LOOP",
        "OWNERSHIP_CLONE_ON_COPY",
        "AI_LAZY_BOX_DYN_ERROR",
        "AI_SILENT_RESULT_DROP",
        "OWNERSHIP_EXPLICIT_CLONE",
        "OWNERSHIP_RESOURCE_LEAK",
        "OWNERSHIP_TYPE_TOO_LARGE",
    ] {
        assert!(
            output_contains(&output, rule),
            "registered lint list must include {rule}:\n{}",
            combined_output(&output)
        );
    }
}

#[test]
fn ownership_arc_mutex_detects_struct_field() {
    let output = run_dylint_on_fixture("arc_mutex_field", FIXTURE_ARC_MUTEX_FIELD);
    assert_dylint_rejects(&output, "OWNERSHIP_ARC_MUTEX", "Arc<Mutex<T>> struct field");
}

#[test]
fn ownership_arc_mutex_detects_deeply_nested_generic_field() {
    let output = run_dylint_on_fixture("arc_mutex_nested", FIXTURE_ARC_MUTEX_NESTED_GENERIC);
    assert_dylint_rejects(
        &output,
        "OWNERSHIP_ARC_MUTEX",
        "Arc<Mutex<T>> nested in Option<Vec<HashMap<_, _>>>",
    );
}

#[test]
fn ownership_type_walk_reports_every_sibling_type_argument() {
    let output = run_dylint_on_fixture("sibling_both_hit", FIXTURE_SIBLING_TYPE_ARGS_BOTH_HIT);
    assert_dylint_rejects(&output, "OWNERSHIP_ARC_MUTEX", "Arc<Mutex<T>> in Result Ok arm");
    assert_dylint_rejects(&output, "AI_LAZY_BOX_DYN_ERROR", "Box<dyn Error> in Result Err arm");
}

#[test]
fn ownership_arc_mutex_detects_arc_rwlock_signature() {
    let output = run_dylint_on_fixture("arc_rwlock_sig", FIXTURE_ARC_RWLOCK_SIGNATURE);
    assert_dylint_rejects(&output, "OWNERSHIP_ARC_MUTEX", "Arc<RwLock<T>> fn parameter");
}

#[test]
fn ownership_arc_mutex_detects_local_binding() {
    let output = run_dylint_on_fixture("arc_mutex_local", FIXTURE_ARC_MUTEX_LOCAL);
    assert_dylint_rejects(&output, "OWNERSHIP_ARC_MUTEX", "Arc::new(Mutex::new(...)) local");
}

#[test]
fn ownership_rc_refcell_detects_struct_field() {
    let output = run_dylint_on_fixture("rc_refcell_field", FIXTURE_RC_REFCELL_FIELD);
    assert_dylint_rejects(&output, "OWNERSHIP_RC_REFCELL", "Rc<RefCell<T>> struct field");
}

#[test]
fn ownership_rc_refcell_detects_rc_cell_local() {
    let output = run_dylint_on_fixture("rc_cell_local", FIXTURE_RC_CELL_LOCAL);
    assert_dylint_rejects(&output, "OWNERSHIP_RC_REFCELL", "Rc<Cell<T>> local binding");
}

#[test]
fn ownership_clone_in_loop_detects_clone_in_for_loop() {
    let output = run_dylint_on_fixture("clone_in_for", FIXTURE_CLONE_IN_FOR_LOOP);
    assert_dylint_rejects(&output, "OWNERSHIP_CLONE_IN_LOOP", ".clone() inside for loop");
}

#[test]
fn ownership_clone_in_loop_detects_to_owned_in_while_loop() {
    let output = run_dylint_on_fixture("to_owned_in_while", FIXTURE_TO_OWNED_IN_WHILE_LOOP);
    assert_dylint_rejects(&output, "OWNERSHIP_CLONE_IN_LOOP", ".to_owned() inside while loop");
}

#[test]
fn ownership_rejects_non_copy_clone_outside_loop_without_misclassifying_it() {
    let output = run_dylint_on_fixture("clone_outside_loop", FIXTURE_CLONE_OUTSIDE_LOOP);
    assert_dylint_rejects(&output, "OWNERSHIP_EXPLICIT_CLONE", "non-Copy clone outside a loop");
    assert!(
        !output_contains(&output, "OWNERSHIP_CLONE_IN_LOOP"),
        "OWNERSHIP_CLONE_IN_LOOP must not fire outside loops:\n{}",
        combined_output(&output)
    );
}

#[test]
fn ownership_clone_on_copy_detects_primitive() {
    let output = run_dylint_on_fixture("clone_on_copy_prim", FIXTURE_CLONE_ON_COPY_PRIMITIVE);
    assert_dylint_rejects(&output, "OWNERSHIP_CLONE_ON_COPY", ".clone() on u64");
}

#[test]
fn ownership_clone_on_copy_detects_copy_struct() {
    let output = run_dylint_on_fixture("clone_on_copy_struct", FIXTURE_CLONE_ON_COPY_STRUCT);
    assert_dylint_rejects(&output, "OWNERSHIP_CLONE_ON_COPY", ".clone() on Copy struct");
}

#[test]
fn ai_lazy_box_dyn_error_detects_return_signature() {
    let output = run_dylint_on_fixture("box_dyn_error_sig", FIXTURE_BOX_DYN_ERROR_SIGNATURE);
    assert_dylint_rejects(&output, "AI_LAZY_BOX_DYN_ERROR", "Box<dyn Error> return type");
}

#[test]
fn ai_lazy_box_dyn_error_detects_send_sync_field() {
    let output =
        run_dylint_on_fixture("box_dyn_error_field", FIXTURE_BOX_DYN_ERROR_SEND_SYNC_FIELD);
    assert_dylint_rejects(
        &output,
        "AI_LAZY_BOX_DYN_ERROR",
        "Box<dyn Error + Send + Sync> struct field",
    );
}

#[test]
fn ai_silent_result_drop_detects_let_underscore_result() {
    let output = run_dylint_on_fixture("silent_result_drop", FIXTURE_SILENT_RESULT_DROP);
    assert_dylint_rejects(&output, "AI_SILENT_RESULT_DROP", "let _ = fallible()");
}

#[test]
fn ai_silent_result_drop_ignores_non_result_underscore() {
    let output =
        run_dylint_on_fixture("non_result_underscore", FIXTURE_NON_RESULT_UNDERSCORE_ALLOWED);
    assert!(
        output.status.success(),
        "let _ on non-Result value must pass:\n{}",
        combined_output(&output)
    );
    assert!(
        !output_contains(&output, "AI_SILENT_RESULT_DROP"),
        "AI_SILENT_RESULT_DROP must not fire on non-Result let _:\n{}",
        combined_output(&output)
    );
}

#[test]
fn ownership_arc_mutex_rejects_self_suppression() {
    let output =
        run_dylint_on_fixture("arc_mutex_self_suppressed", FIXTURE_SELF_SUPPRESSED_ARC_MUTEX);
    assert!(
        !output.status.success(),
        "self-suppressed ownership_arc_mutex must be rejected:\n{}",
        combined_output(&output)
    );
    assert!(
        output_contains(&output, "BYPASS_REQUIRED_LINT_WEAKENING")
            || output_contains(&output, "incompatible with previous forbid"),
        "self-suppression must trigger BYPASS_REQUIRED_LINT_WEAKENING or forbid error:\n{}",
        combined_output(&output)
    );
}

#[test]
fn ownership_surface_exempts_cfg_test_and_passes_clean_rust() {
    let test_output = run_dylint_on_fixture("cfg_test_exempt", FIXTURE_CFG_TEST_EXEMPT);
    assert!(
        test_output.status.success(),
        "#[cfg(test)] fixture must pass dylint:\n{}",
        combined_output(&test_output)
    );
    let clean_output = run_dylint_on_fixture("clean_idiomatic", FIXTURE_CLEAN_IDIOMATIC_RUST);
    assert!(
        clean_output.status.success(),
        "clean idiomatic Rust fixture must pass dylint:\n{}",
        combined_output(&clean_output)
    );
}

#[test]
fn ownership_arc_mutex_detects_hit_behind_exponential_alias_tree() {
    let output =
        run_dylint_on_fixture("deep_alias_arc_mutex", &deep_alias_fixture("Arc<Mutex<u8>>"));
    assert_dylint_rejects(
        &output,
        "OWNERSHIP_ARC_MUTEX",
        "Arc<Mutex<T>> after a 2^13-node alias tree of repeated types",
    );
    assert!(
        !output_contains(&output, "OWNERSHIP_TYPE_TOO_LARGE"),
        "repeated alias types must collapse to a few distinct nodes, not exhaust the walk:\n{}",
        combined_output(&output)
    );
}

#[test]
fn ownership_type_walk_passes_clean_exponential_alias_tree() {
    let output = run_dylint_on_fixture("deep_alias_clean", &deep_alias_fixture("u8"));
    assert!(
        output.status.success(),
        "a clean 2^13-node alias tree of repeated types must pass:\n{}",
        combined_output(&output)
    );
    assert!(
        !output_contains(&output, "OWNERSHIP_TYPE_TOO_LARGE"),
        "repeated alias types must not report a walk-limit failure:\n{}",
        combined_output(&output)
    );
}

#[test]
fn ownership_type_walk_fails_closed_when_distinct_types_exceed_cap() {
    let output = run_dylint_on_fixture("wide_distinct_types", &wide_distinct_type_fixture());
    assert_dylint_rejects(
        &output,
        "OWNERSHIP_TYPE_TOO_LARGE",
        "a field type with 4161 distinct nested types, over the 4096-node walk cap",
    );
    assert!(
        output_contains(&output, "type too large to analyse"),
        "walk-limit diagnostic must say the type was too large to analyse:\n{}",
        combined_output(&output)
    );
}

#[test]
fn ownership_type_too_large_rejects_self_suppression() {
    let output = run_dylint_on_fixture(
        "type_too_large_self_suppressed",
        FIXTURE_SELF_SUPPRESSED_TYPE_TOO_LARGE,
    );
    assert_dylint_rejects(
        &output,
        "BYPASS_REQUIRED_LINT_WEAKENING",
        "crate-level allow of ownership_type_too_large",
    );
}
