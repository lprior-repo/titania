use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::LazyLock,
};

type Report = BTreeSet<(String, usize)>;

const MARKER: &str = "//~ ";
const MANIFEST: &str = "[package]\nname = \"fixture\"\nversion = \"0.0.0\"\nedition = \"2021\"\n";

const DISCARDED_RESULTS: &str = r#"
fn fallible() -> Result<u32, String> {
    Err(String::from("boom"))
}

pub fn named_binding() {
    let _ignored = fallible(); //~ AI_SILENT_RESULT_DROP
}

pub fn tuple_pattern() -> u32 {
    let (_, kept) = (fallible(), 3); //~ AI_SILENT_RESULT_DROP
    kept
}

pub fn assignment() {
    _ = fallible(); //~ AI_SILENT_RESULT_DROP
}

pub struct Scratch(pub std::path::PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _cleanup_result = std::fs::remove_dir_all(&self.0);
    }
}

pub async fn unused_parameter(_outcome: Result<u32, String>) {}

pub fn unwrapped_value() -> Result<(), String> {
    let _value = fallible()?;
    Ok(())
}
"#;

const HIDDEN_TYPES: &str = r#"
use std::cell::RefCell;
use std::error::Error;
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};

pub struct Hidden {
    pub tuple: (Arc<Mutex<u8>>, u8), //~ OWNERSHIP_ARC_MUTEX
    pub array: [Rc<RefCell<u8>>; 1], //~ OWNERSHIP_RC_REFCELL
    pub slice: &'static [Rc<RefCell<u8>>], //~ OWNERSHIP_RC_REFCELL
    pub raw: *const Arc<Mutex<u8>>, //~ OWNERSHIP_ARC_MUTEX
    pub function: fn(u8) -> Box<dyn Error>, //~ AI_LAZY_BOX_DYN_ERROR
    pub closure: Box<dyn Fn(Arc<Mutex<u8>>)>, //~ OWNERSHIP_ARC_MUTEX
    pub honest: (u8, [String; 2], &'static [u8], fn(u8) -> u8, Box<dyn Fn(u8)>),
}

pub static SHARED: OnceLock<Arc<Mutex<u8>>> = OnceLock::new(); //~ OWNERSHIP_ARC_MUTEX
pub const NOTHING: Option<Rc<RefCell<u8>>> = None; //~ OWNERSHIP_RC_REFCELL
pub static NAMES: [&str; 1] = ["honest"];
"#;

const PATH_CALLS: &str = r#"
#[derive(Clone)]
pub struct Derived {
    pub copied: u32,
    pub owned: String,
}

pub struct Wheel(pub u8);

impl Wheel {
    pub fn cycle(&self) -> u8 {
        self.0
    }
}

pub fn clones(name: &String, copied: u32) -> Vec<String> {
    let mut names = vec![Clone::clone(name)];
    for _ in 0..2 {
        names.push(Clone::clone(name)); //~ OWNERSHIP_CLONE_IN_LOOP
        names.push(String::clone(name)); //~ OWNERSHIP_CLONE_IN_LOOP
        names.push(ToOwned::to_owned(name.as_str())); //~ OWNERSHIP_CLONE_IN_LOOP
    }
    let _same = u32::clone(&copied); //~ OWNERSHIP_CLONE_ON_COPY
    names
}

pub fn endless() -> impl Iterator<Item = u32> {
    let source = std::iter::repeat; //~ BOUNDED_EXECUTION_UNBOUNDED_ITERATOR
    source(1_u32)
}

pub fn endless_cycle(items: Vec<u32>) -> impl Iterator<Item = u32> {
    Iterator::cycle(items.into_iter()) //~ BOUNDED_EXECUTION_UNBOUNDED_ITERATOR
}

pub fn turn(wheel: &Wheel) -> u8 {
    wheel.cycle()
}

pub fn panics_on_success(result: Result<u32, u32>, other: Result<u32, u32>) -> u32 {
    result.unwrap_err() //~ FUNC_UNWRAP_USED
        + other.expect_err("must fail") //~ FUNC_EXPECT_USED
}
"#;

const HIDDEN_PANICS: &str = r#"
macro_rules! give_up {
    () => {
        panic!("hidden") //~ HOLZMAN_PANIC_PANIC
    };
}

macro_rules! require {
    ($condition:expr) => {
        assert!($condition) //~ HOLZMAN_PANIC_ASSERT
    };
}

pub fn from_local_macros(flag: bool) {
    require!(flag);
    give_up!()
}

pub fn from_an_argument() -> Vec<u8> {
    vec![todo!()] //~ HOLZMAN_PANIC_TODO
}

pub fn honest(flag: bool) -> String {
    debug_assert!(flag);
    format!("{flag}")
}
"#;

const OPEN_RANGES: &str = r#"
pub fn spin() {
    for _ in 0.. {} //~ BOUNDED_EXECUTION_UNBOUNDED_LOOP
}

pub fn spin_in_parentheses() {
    for _ in (1_u8..) {} //~ BOUNDED_EXECUTION_UNBOUNDED_LOOP
}

pub fn finite(items: &[u8]) -> usize {
    let mut total = 0_usize;
    for (index, _) in (0..).zip(items) {
        total = index;
    }
    for index in 0..3 {
        total = index;
    }
    total
}
"#;

const NESTED_WEAKENING: &str = r#"
mod inner {
    #![allow(clippy::unwrap_used)] //~ BYPASS_REQUIRED_LINT_WEAKENING
}

#[allow(unsafe_code)] //~ BYPASS_REQUIRED_LINT_WEAKENING
mod outer {}

pub mod nested {
    #[warn(clippy::expect_used)] //~ BYPASS_REQUIRED_LINT_WEAKENING
    fn lowered() {}

    #[allow(dead_code)]
    fn unrelated() {}

    #[deny(clippy::panic)]
    fn stricter() {
        lowered();
    }
}
"#;

const PUBLIC_PARTS: &str = r#"
pub struct Open {
    #[allow(missing_docs)] //~ BYPASS_PUB_ALLOW
    pub field: u8,
    #[allow(dead_code)]
    private: u8,
}

pub enum Choice {
    #[allow(missing_docs)] //~ BYPASS_PUB_ALLOW
    First,
}
"#;

const TEST_MODULE: &str = r#"
pub fn production() -> u8 {
    1
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    fn fallible() -> Result<u8, u8> {
        Ok(1)
    }

    #[test]
    fn exempt() {
        let shared = Arc::new(Mutex::new(1_u8));
        let _ignored = fallible();
        let _ = fallible();
        let _number = fallible().unwrap();
        let _maybe = fallible().ok();
        let _items = std::iter::repeat(1_u8).take(1);
        let _again = [1_u8].iter().cycle().take(1);
        while false {}
        loop {
            break;
        }
        for _ in 0..2 {
            drop(shared.clone());
        }
        assert_eq!(vec![1_u8], vec![production_value()]);
    }

    fn production_value() -> u8 {
        super::production()
    }
}

#[cfg(not(test))]
mod shipped {
    pub fn never_in_tests() {}
}

#[cfg(unix)]
mod platform {
    pub fn read(value: Option<u8>) -> u8 {
        value.unwrap() //~ FUNC_UNWRAP_USED
    }
}

pub fn read(value: Option<u8>) -> u8 {
    platform::read(value)
}
"#;

fn workspace_root() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

fn text(output: &Output) -> String {
    [&output.stdout, &output.stderr].map(|bytes| String::from_utf8_lossy(bytes)).join("\n")
}

fn find_library(root: &Path) -> Option<PathBuf> {
    let prefix = format!("{}titania_dylint@", std::env::consts::DLL_PREFIX);
    std::fs::read_dir(root).ok()?.filter_map(Result::ok).map(|entry| entry.path()).find_map(
        |path| {
            if path.is_dir() {
                return find_library(&path);
            }
            let name = path.file_name()?.to_str()?;
            (name.starts_with(&prefix) && name.ends_with(std::env::consts::DLL_SUFFIX))
                .then_some(path)
        },
    )
}

static LIBRARY: LazyLock<PathBuf> = LazyLock::new(|| {
    let output = Command::new("cargo")
        .current_dir(workspace_root())
        .args(["dylint", "list", "--all"])
        .output()
        .expect("cargo-dylint must be installed");
    assert!(output.status.success(), "{}", text(&output));
    let target =
        std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| PathBuf::from("target"), PathBuf::from);
    find_library(&workspace_root().join(target).join("dylint/libraries"))
        .expect("cargo dylint must build libtitania_dylint")
});

fn run(name: &str, source: &str, targets: &[&str]) -> Output {
    let fixture =
        std::env::temp_dir().join(format!("titania_dylint_evasion_{name}_{}", std::process::id()));
    let manifest = fixture.join("Cargo.toml");
    std::fs::create_dir_all(fixture.join("src")).expect("source folder");
    std::fs::write(&manifest, MANIFEST).expect("manifest");
    std::fs::write(fixture.join("src/lib.rs"), source).expect("source");
    let output = Command::new("cargo")
        .current_dir(workspace_root())
        .args(["dylint", "--no-metadata", "--lib-path"])
        .arg(LIBRARY.as_path())
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--")
        .args(targets)
        .env("CARGO_TARGET_DIR", fixture.join("target"))
        .output()
        .expect("cargo dylint must run");
    drop(std::fs::remove_dir_all(&fixture));
    output
}

fn expected(source: &str) -> Report {
    source
        .lines()
        .enumerate()
        .filter_map(|(index, line)| {
            let (_, rule) = line.split_once(MARKER)?;
            Some((rule.to_owned(), index + 1))
        })
        .collect()
}

fn reported(output: &str) -> Report {
    let lines = output.lines().collect::<Vec<_>>();
    lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| {
            let (rule, _) = line.strip_prefix("error: ")?.split_once(": ")?;
            let place = lines[index..].iter().find_map(|next| next.split_once("src/lib.rs:"))?;
            let line = place.1.split(':').next()?.parse().ok()?;
            Some((rule.to_owned(), line))
        })
        .collect()
}

fn check(name: &str, source: &str, targets: &[&str]) {
    let output = text(&run(name, source, targets));
    assert_eq!(reported(&output), expected(source), "{output}");
}

#[test]
fn a_discarded_result_is_found_behind_a_name_or_a_tuple() {
    check("discarded_results", DISCARDED_RESULTS, &["--lib"]);
}

#[test]
fn banned_types_are_found_inside_every_kind_of_type() {
    check("hidden_types", HIDDEN_TYPES, &["--lib"]);
}

#[test]
fn a_method_called_by_path_counts_like_a_method_call() {
    check("path_calls", PATH_CALLS, &["--lib"]);
}

#[test]
fn a_panic_is_found_inside_local_macros_and_macro_arguments() {
    check("hidden_panics", HIDDEN_PANICS, &["--lib"]);
}

#[test]
fn a_for_loop_over_an_open_range_is_unbounded() {
    check("open_ranges", OPEN_RANGES, &["--lib"]);
}

#[test]
fn a_required_lint_cannot_be_weakened_below_the_crate_root() {
    check("nested_weakening", NESTED_WEAKENING, &["--lib"]);
}

#[test]
fn allow_on_a_public_field_or_variant_is_found() {
    check("public_parts", PUBLIC_PARTS, &["--lib"]);
}

#[test]
fn only_a_cfg_test_module_is_exempt_when_tests_are_compiled() {
    check("test_module", TEST_MODULE, &["--lib", "--profile", "test"]);
}
