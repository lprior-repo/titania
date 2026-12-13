use std::{
    path::{Path, PathBuf},
    process::Command,
};

const FIXTURE_PUB_ALLOW: &str = r#"
#[allow(dead_code)]
pub fn public_api() {}
"#;

const FIXTURE_PUB_ALLOW_WARNINGS: &str = r#"
#[allow(warnings)]
pub fn public_api() {}
"#;

const FIXTURE_PUB_ALLOW_SELF_SUPPRESSED: &str = r#"
#![allow(bypass_pub_allow)]

#[allow(dead_code)]
pub fn public_api() {}
"#;

const FIXTURE_PUB_CRATE_ALLOW: &str = r#"
#[allow(dead_code)]
pub(crate) fn crate_api() {}
"#;

const FIXTURE_WEAKEN_FORBID: &str = r#"
#![allow(unsafe_code)]

pub fn kept() {}
"#;

const FIXTURE_WEAKEN_UNWRAP: &str = r#"
#![allow(clippy::unwrap_used)]

pub fn kept() {}
"#;

const FIXTURE_WEAKEN_LET_UNDERSCORE: &str = r#"
#![allow(clippy::let_underscore_must_use)]

pub fn kept() {}
"#;

const FIXTURE_WEAKEN_WARNINGS: &str = r#"
#![allow(warnings)]

pub fn kept() {}
"#;

const FIXTURE_WEAKEN_BARE_URLS: &str = r#"
#![allow(rustdoc::bare_urls)]

pub fn kept() {}
"#;

const FIXTURE_WEAKEN_SELF_SUPPRESSED: &str = r#"
#![allow(bypass_required_lint_weakening)]
#![allow(warnings)]

pub fn kept() {}
"#;

const FIXTURE_NO_WEAKEN: &str = r#"
#![deny(clippy::unwrap_used)]
#![forbid(unsafe_code)]

pub fn kept() {}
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
    let target_dir = std::env::var("CARGO_TARGET_DIR")
        .ok()
        .map(|s| PathBuf::from(&s))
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

fn assert_lint_name_is_recognized(output: &std::process::Output, context: &str) {
    assert!(
        !output_contains(output, "unknown lint") && !output_contains(output, "unknown tool name"),
        "self-suppression fixture must use a recognized lint name for {context}:\n{}",
        combined_output(output)
    );
}

fn assert_self_suppression_rejected(
    output: &std::process::Output,
    lint_name: &str,
    rule: &str,
    context: &str,
) {
    assert!(
        !output.status.success(),
        "cargo dylint must reject self-suppression for {context}:\n{}",
        combined_output(output)
    );
    assert_lint_name_is_recognized(output, context);
    assert!(
        output_contains(output, rule)
            || (output_contains(output, "incompatible with previous forbid")
                && output_contains(output, lint_name)),
        "self-suppression must either emit {rule} or be blocked by default forbid for {context}:\n{}",
        combined_output(output)
    );
}

#[test]
fn bypass_pub_allow_is_registered_by_cargo_dylint() {
    let output = cargo_dylint_list_output();
    assert!(
        output.status.success(),
        "cargo dylint list --all must load the Titania library:\n{}",
        combined_output(&output)
    );
    assert!(
        output_contains(&output, "BYPASS_PUB_ALLOW"),
        "registered lint list must include BYPASS_PUB_ALLOW:\n{}",
        combined_output(&output)
    );
}

#[test]
fn bypass_pub_allow_detects_public_allow_attribute() {
    let output = run_dylint_on_fixture("pub_allow", FIXTURE_PUB_ALLOW);
    assert_dylint_rejects(&output, "BYPASS_PUB_ALLOW", "`#[allow]` pub fn");
}

#[test]
fn bypass_pub_allow_detects_public_allow_warnings() {
    let output = run_dylint_on_fixture("pub_allow_warnings", FIXTURE_PUB_ALLOW_WARNINGS);
    assert_dylint_rejects(&output, "BYPASS_PUB_ALLOW", "public API allowing warnings");
}

#[test]
fn bypass_pub_allow_rejects_self_suppression() {
    let output =
        run_dylint_on_fixture("pub_allow_self_suppressed", FIXTURE_PUB_ALLOW_SELF_SUPPRESSED);
    assert_self_suppression_rejected(
        &output,
        "bypass_pub_allow",
        "BYPASS_PUB_ALLOW",
        "self-suppressed public allow",
    );
}

#[test]
fn bypass_pub_allow_ignores_pub_crate_allow_attribute() {
    let output = run_dylint_on_fixture("pub_crate_allow", FIXTURE_PUB_CRATE_ALLOW);
    assert!(
        output.status.success(),
        "pub(crate) allow fixture should not fail dylint execution:\n{}",
        combined_output(&output)
    );
    assert!(
        !output_contains(&output, "BYPASS_PUB_ALLOW"),
        "BYPASS_PUB_ALLOW must not fire on `pub(crate)` items:\n{}",
        combined_output(&output)
    );
}

#[test]
fn bypass_required_lint_weakening_is_registered_by_cargo_dylint() {
    let output = cargo_dylint_list_output();
    assert!(
        output.status.success(),
        "cargo dylint list --all must load the Titania library:\n{}",
        combined_output(&output)
    );
    assert!(
        output_contains(&output, "BYPASS_REQUIRED_LINT_WEAKENING"),
        "registered lint list must include BYPASS_REQUIRED_LINT_WEAKENING:\n{}",
        combined_output(&output)
    );
}

#[test]
fn bypass_required_lint_weakening_detects_forbid_downgrade() {
    let output = run_dylint_on_fixture("weaken_forbid", FIXTURE_WEAKEN_FORBID);
    assert_dylint_rejects(&output, "BYPASS_REQUIRED_LINT_WEAKENING", "unsafe_code allow");
}

#[test]
fn bypass_required_lint_weakening_detects_deny_unwrap_removal() {
    let output = run_dylint_on_fixture("weaken_unwrap", FIXTURE_WEAKEN_UNWRAP);
    assert_dylint_rejects(&output, "BYPASS_REQUIRED_LINT_WEAKENING", "clippy::unwrap_used allow");
}

#[test]
fn bypass_required_lint_weakening_detects_let_underscore_removal() {
    let output = run_dylint_on_fixture("weaken_let_underscore", FIXTURE_WEAKEN_LET_UNDERSCORE);
    assert_dylint_rejects(
        &output,
        "BYPASS_REQUIRED_LINT_WEAKENING",
        "clippy::let_underscore_must_use allow",
    );
}

#[test]
fn bypass_required_lint_weakening_detects_allow_warnings() {
    let output = run_dylint_on_fixture("weaken_warnings", FIXTURE_WEAKEN_WARNINGS);
    assert_dylint_rejects(&output, "BYPASS_REQUIRED_LINT_WEAKENING", "crate allowing warnings");
}

#[test]
fn bypass_required_lint_weakening_detects_bare_urls_removal() {
    let output = run_dylint_on_fixture("weaken_bare_urls", FIXTURE_WEAKEN_BARE_URLS);
    assert_dylint_rejects(&output, "BYPASS_REQUIRED_LINT_WEAKENING", "rustdoc::bare_urls allow");
}

#[test]
fn bypass_required_lint_weakening_rejects_self_suppression() {
    let output = run_dylint_on_fixture("weaken_self_suppressed", FIXTURE_WEAKEN_SELF_SUPPRESSED);
    assert_self_suppression_rejected(
        &output,
        "bypass_required_lint_weakening",
        "BYPASS_REQUIRED_LINT_WEAKENING",
        "self-suppressed required-lint weakening",
    );
}

#[test]
fn bypass_required_lint_weakening_ignores_preserved_lints() {
    let output = run_dylint_on_fixture("no_weaken", FIXTURE_NO_WEAKEN);
    assert!(
        output.status.success(),
        "preserved-lint fixture should pass dylint execution:\n{}",
        combined_output(&output)
    );
    assert!(
        !output_contains(&output, "BYPASS_REQUIRED_LINT_WEAKENING"),
        "BYPASS_REQUIRED_LINT_WEAKENING must not fire when required lints are preserved:\n{}",
        combined_output(&output)
    );
}

const FIXTURE_WEAKEN_EXPECT: &str = r#"
#![allow(clippy::expect_used)]

pub fn kept() {}
"#;

const FIXTURE_WEAKEN_PANIC: &str = r#"
#![allow(clippy::panic)]

pub fn kept() {}
"#;

const FIXTURE_ASSOC_PUB_ALLOW: &str = r#"
pub struct Api;

impl Api {
    #[allow(dead_code)]
    pub fn method(&self) {}
}
"#;

const FIXTURE_ASSOC_PUB_CRATE_ALLOW: &str = r#"
pub struct Api;

impl Api {
    #[allow(dead_code)]
    pub(crate) fn method(&self) {}
}
"#;

const FIXTURE_TRAIT_PUB_ALLOW: &str = r#"
pub trait PublicTrait {
    #[allow(dead_code)]
    fn trait_method(&self);
}
"#;

const FIXTURE_MACRO_ASSOC_PUB_ALLOW: &str = r#"
macro_rules! impl_method {
    ($name:ident) => {
        #[allow(dead_code)]
        pub fn $name(&self) {}
    };
}

pub struct Api;

impl Api {
    impl_method!(method);
}
"#;

#[test]
fn bypass_required_lint_weakening_detects_expect_used_removal() {
    let output = run_dylint_on_fixture("weaken_expect", FIXTURE_WEAKEN_EXPECT);
    assert_dylint_rejects(&output, "BYPASS_REQUIRED_LINT_WEAKENING", "clippy::expect_used allow");
}

#[test]
fn bypass_required_lint_weakening_detects_panic_removal() {
    let output = run_dylint_on_fixture("weaken_panic", FIXTURE_WEAKEN_PANIC);
    assert_dylint_rejects(&output, "BYPASS_REQUIRED_LINT_WEAKENING", "clippy::panic allow");
}

const FIXTURE_WEAKEN_UNUSED: &str = r#"
#![allow(unused)]

pub fn kept() {}
"#;

const FIXTURE_WEAKEN_CLIPPY_STYLE: &str = r#"
#![allow(clippy::style)]

pub fn kept() {}
"#;

#[test]
fn bypass_required_lint_weakening_detects_unused_group() {
    let output = run_dylint_on_fixture("weaken_unused", FIXTURE_WEAKEN_UNUSED);
    assert_dylint_rejects(&output, "BYPASS_REQUIRED_LINT_WEAKENING", "`#![allow(unused)]`");
}

#[test]
fn bypass_required_lint_weakening_detects_clippy_style_group() {
    let output = run_dylint_on_fixture("weaken_clippy_style", FIXTURE_WEAKEN_CLIPPY_STYLE);
    assert_dylint_rejects(&output, "BYPASS_REQUIRED_LINT_WEAKENING", "`#![allow(clippy::style)]`");
}

#[test]
fn bypass_pub_allow_detects_public_associated_fn() {
    let output = run_dylint_on_fixture("assoc_pub_allow", FIXTURE_ASSOC_PUB_ALLOW);
    assert_dylint_rejects(&output, "BYPASS_PUB_ALLOW", "`#[allow]` on pub associated fn");
}

#[test]
fn bypass_pub_allow_ignores_pub_crate_associated_fn() {
    let output = run_dylint_on_fixture("assoc_pub_crate_allow", FIXTURE_ASSOC_PUB_CRATE_ALLOW);
    assert!(
        output.status.success(),
        "pub(crate) associated fn fixture should not fail dylint execution:\n{}",
        combined_output(&output)
    );
    assert!(
        !output_contains(&output, "BYPASS_PUB_ALLOW"),
        "BYPASS_PUB_ALLOW must not fire on `pub(crate)` associated items:\n{}",
        combined_output(&output)
    );
}

#[test]
fn bypass_pub_allow_detects_public_trait_method() {
    let output = run_dylint_on_fixture("trait_pub_allow", FIXTURE_TRAIT_PUB_ALLOW);
    assert_dylint_rejects(&output, "BYPASS_PUB_ALLOW", "`#[allow]` on pub trait method");
    assert!(
        !output_contains(&output, "BYPASS_ATTR_CONTEXT"),
        "BYPASS_ATTR_CONTEXT must not fire on direct #[allow] on pub trait method:\n{}",
        combined_output(&output)
    );
}

#[test]
fn bypass_attr_context_detects_macro_generated_associated_method() {
    let output = run_dylint_on_fixture("macro_assoc_pub_allow", FIXTURE_MACRO_ASSOC_PUB_ALLOW);
    assert_dylint_rejects(
        &output,
        "BYPASS_ATTR_CONTEXT",
        "`#[allow]` generated by macro on pub associated fn",
    );
    assert!(
        !output_contains(&output, "BYPASS_PUB_ALLOW"),
        "BYPASS_PUB_ALLOW must not fire when #[allow] comes from macro expansion:\n{}",
        combined_output(&output)
    );
}

const PROC_MACRO_HELPER_MANIFEST: &str = r#"[package]
name = "allow_shim"
version = "0.0.0"
edition = "2021"

[lib]
proc-macro = true
path = "src/lib.rs"
"#;

const PROC_MACRO_CONSUMER_MANIFEST: &str = r#"[package]
name = "fixture"
version = "0.0.0"
edition = "2021"

[lib]
path = "src/lib.rs"

[dependencies]
allow_shim = { path = "../allow_shim" }
"#;

const FIXTURE_PROC_MACRO_HELPER_PASS_THROUGH: &str = r#"
extern crate proc_macro;

use proc_macro::TokenStream;

#[proc_macro_attribute]
pub fn pass_through(_attr: TokenStream, item: TokenStream) -> TokenStream {
    item
}
"#;

const FIXTURE_PROC_MACRO_CONSUMER_BENIGN: &str = r#"
#[allow_shim::pass_through]
pub fn plain_api() {}
"#;

const FIXTURE_PROC_MACRO_HELPER_CONCEAL_ALLOW: &str = r##"
extern crate proc_macro;

use proc_macro::TokenStream;
use std::str::FromStr;

#[proc_macro_attribute]
pub fn conceal_allow(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let concealed =
        TokenStream::from_str("#[allow(dead_code)]").unwrap_or_else(|_| TokenStream::new());
    let mut output = concealed;
    output.extend(item);
    output
}
"##;

const FIXTURE_PROC_MACRO_CONSUMER_CONCEALED_FN: &str = r#"
#[allow_shim::conceal_allow]
pub fn concealed_api() {}
"#;

const FIXTURE_PROC_MACRO_CONSUMER_CONCEALED_ASSOC_FN: &str = r#"
pub struct Api;

impl Api {
    #[allow_shim::conceal_allow]
    pub fn concealed_method(&self) {}
}
"#;

fn run_dylint_on_proc_macro_fixture(
    test_name: &str,
    helper_code: &str,
    consumer_code: &str,
) -> std::process::Output {
    let tmp_dir =
        std::env::temp_dir().join(format!("titania_dylint_{test_name}_{}", std::process::id()));
    let helper_dir = tmp_dir.join("allow_shim");
    let helper_src = helper_dir.join("src");
    std::fs::create_dir_all(&helper_src).expect("create proc-macro helper src directory");
    std::fs::write(helper_src.join("lib.rs"), helper_code).expect("write proc-macro helper source");
    std::fs::write(helper_dir.join("Cargo.toml"), PROC_MACRO_HELPER_MANIFEST)
        .expect("write proc-macro helper manifest");
    let consumer_dir = tmp_dir.join("fixture");
    let consumer_src = consumer_dir.join("src");
    std::fs::create_dir_all(&consumer_src).expect("create proc-macro consumer src directory");
    std::fs::write(consumer_src.join("lib.rs"), consumer_code).expect("write consumer source");
    let manifest = consumer_dir.join("Cargo.toml");
    std::fs::write(&manifest, PROC_MACRO_CONSUMER_MANIFEST).expect("write consumer manifest");

    let output = Command::new("cargo")
        .current_dir(workspace_root())
        .arg("dylint")
        .arg("--lib-path")
        .arg(dylint_library_path())
        .arg("--manifest-path")
        .arg(&manifest)
        .env("CARGO_TARGET_DIR", tmp_dir.join("target"))
        .output()
        .expect("cargo-dylint must run against proc-macro fixture manifest");

    drop(std::fs::remove_dir_all(&tmp_dir));
    output
}

#[test]
fn bypass_attr_context_ignores_benign_proc_macro() {
    let output = run_dylint_on_proc_macro_fixture(
        "proc_macro_benign",
        FIXTURE_PROC_MACRO_HELPER_PASS_THROUGH,
        FIXTURE_PROC_MACRO_CONSUMER_BENIGN,
    );
    assert!(
        output.status.success(),
        "benign proc-macro fixture should pass dylint execution:\n{}",
        combined_output(&output)
    );
    assert!(
        !output_contains(&output, "BYPASS_ATTR_CONTEXT"),
        "BYPASS_ATTR_CONTEXT must not fire when a proc-macro injects nothing:\n{}",
        combined_output(&output)
    );
    assert!(
        !output_contains(&output, "BYPASS_PUB_ALLOW"),
        "BYPASS_PUB_ALLOW must not fire when a proc-macro injects nothing:\n{}",
        combined_output(&output)
    );
}

#[test]
fn bypass_attr_context_detects_proc_macro_injected_allow() {
    let output = run_dylint_on_proc_macro_fixture(
        "proc_macro_concealed_fn",
        FIXTURE_PROC_MACRO_HELPER_CONCEAL_ALLOW,
        FIXTURE_PROC_MACRO_CONSUMER_CONCEALED_FN,
    );
    assert_dylint_rejects(
        &output,
        "BYPASS_ATTR_CONTEXT",
        "`#[allow(...)]` injected by proc-macro on pub fn",
    );
    assert!(
        !output_contains(&output, "BYPASS_PUB_ALLOW"),
        "BYPASS_PUB_ALLOW must not fire when #[allow(...)] is injected by a proc-macro:\n{}",
        combined_output(&output)
    );
}

const FIXTURE_COMPILER_SCAFFOLDING: &str = r#"
#![feature(rustc_private)]

extern crate rustc_lint;
extern crate rustc_session;

use rustc_lint::LateLintPass;
use rustc_session::{declare_lint, impl_lint_pass};

declare_lint! {
    pub FIXTURE_SCAFFOLD_LINT,
    Allow,
    "FIXTURE_SCAFFOLD_LINT: fixture lint declared through compiler scaffolding"
}

struct FixturePass;

impl_lint_pass!(FixturePass => [FIXTURE_SCAFFOLD_LINT]);

impl<'tcx> LateLintPass<'tcx> for FixturePass {}
"#;

const FIXTURE_SPOOFED_SCAFFOLDING_MACRO: &str = r#"
macro_rules! impl_lint_pass {
    () => {
        pub struct SpoofedPass;

        impl SpoofedPass {
            #[allow(unused)]
            pub fn lint_vec(&self) {}
        }
    };
}

impl_lint_pass!();
"#;

#[test]
fn bypass_attr_context_ignores_compiler_lint_scaffolding() {
    let output = run_dylint_on_fixture("compiler_scaffolding", FIXTURE_COMPILER_SCAFFOLDING);
    assert!(
        output.status.success(),
        "compiler scaffolding fixture should pass dylint execution:\n{}",
        combined_output(&output)
    );
    assert!(
        !output_contains(&output, "BYPASS_ATTR_CONTEXT"),
        "BYPASS_ATTR_CONTEXT must not fire on rustc declare_lint!/impl_lint_pass! scaffolding:\n{}",
        combined_output(&output)
    );
    assert!(
        !output_contains(&output, "BYPASS_PUB_ALLOW"),
        "BYPASS_PUB_ALLOW must not fire on rustc declare_lint!/impl_lint_pass! scaffolding:\n{}",
        combined_output(&output)
    );
}

#[test]
fn bypass_attr_context_detects_spoofed_scaffolding_macro() {
    let output = run_dylint_on_fixture("spoofed_scaffolding", FIXTURE_SPOOFED_SCAFFOLDING_MACRO);
    assert_dylint_rejects(
        &output,
        "BYPASS_ATTR_CONTEXT",
        "`#[allow]` hidden by a local macro merely named impl_lint_pass",
    );
    assert!(
        !output_contains(&output, "BYPASS_PUB_ALLOW"),
        "BYPASS_PUB_ALLOW must not fire when #[allow] comes from macro expansion:\n{}",
        combined_output(&output)
    );
}

const FAKE_RUSTC_SESSION_MANIFEST: &str = r#"[package]
name = "rustc_session"
version = "0.0.0"
edition = "2021"

[lib]
path = "src/lib.rs"
"#;

const FIXTURE_FAKE_RUSTC_SESSION_HELPER: &str = r#"
#[macro_export]
macro_rules! impl_lint_pass {
    ($item:item) => {
        #[allow(dead_code)]
        $item
    };
}

#[macro_export]
macro_rules! declare_lint {
    () => {
        #[allow(dead_code)]
        pub fn concealed_by_declare() {}
    };
}
"#;

const FAKE_RUSTC_SESSION_CONSUMER_MANIFEST: &str = r#"[package]
name = "fixture"
version = "0.0.0"
edition = "2021"

[lib]
path = "src/lib.rs"

[dependencies]
rustc_session = { path = "../rustc_session" }
"#;

const FIXTURE_FAKE_SESSION_CONSUMER_IMPL: &str = r#"
rustc_session::impl_lint_pass! {
    pub fn concealed() {}
}
"#;

const FIXTURE_FAKE_SESSION_CONSUMER_DECLARE: &str = r#"
rustc_session::declare_lint!();
"#;

fn run_dylint_on_named_macro_fixture(
    test_name: &str,
    helper_dir_name: &str,
    helper_manifest: &str,
    helper_code: &str,
    consumer_manifest: &str,
    consumer_code: &str,
) -> std::process::Output {
    let tmp_dir =
        std::env::temp_dir().join(format!("titania_dylint_{test_name}_{}", std::process::id()));
    let helper_dir = tmp_dir.join(helper_dir_name);
    let helper_src = helper_dir.join("src");
    std::fs::create_dir_all(&helper_src).expect("create macro helper src directory");
    std::fs::write(helper_src.join("lib.rs"), helper_code).expect("write macro helper source");
    std::fs::write(helper_dir.join("Cargo.toml"), helper_manifest)
        .expect("write macro helper manifest");
    let consumer_dir = tmp_dir.join("fixture");
    let consumer_src = consumer_dir.join("src");
    std::fs::create_dir_all(&consumer_src).expect("create macro consumer src directory");
    std::fs::write(consumer_src.join("lib.rs"), consumer_code)
        .expect("write macro consumer source");
    let manifest = consumer_dir.join("Cargo.toml");
    std::fs::write(&manifest, consumer_manifest).expect("write macro consumer manifest");

    let output = Command::new("cargo")
        .current_dir(workspace_root())
        .arg("dylint")
        .arg("--lib-path")
        .arg(dylint_library_path())
        .arg("--manifest-path")
        .arg(&manifest)
        .env("CARGO_TARGET_DIR", tmp_dir.join("target"))
        .output()
        .expect("cargo-dylint must run against macro fixture manifest");

    drop(std::fs::remove_dir_all(&tmp_dir));
    output
}

#[test]
fn bypass_attr_context_detects_fake_rustc_session_impl_lint_pass() {
    let output = run_dylint_on_named_macro_fixture(
        "fake_rustc_session_impl",
        "rustc_session",
        FAKE_RUSTC_SESSION_MANIFEST,
        FIXTURE_FAKE_RUSTC_SESSION_HELPER,
        FAKE_RUSTC_SESSION_CONSUMER_MANIFEST,
        FIXTURE_FAKE_SESSION_CONSUMER_IMPL,
    );
    assert_dylint_rejects(
        &output,
        "BYPASS_ATTR_CONTEXT",
        "`#[allow]` injected by a path-dependency crate named rustc_session through an impl_lint_pass-shaped macro",
    );
    assert!(
        !output_contains(&output, "BYPASS_PUB_ALLOW"),
        "BYPASS_PUB_ALLOW must not fire when #[allow] comes from macro expansion:\n{}",
        combined_output(&output)
    );
}

#[test]
fn bypass_attr_context_detects_fake_rustc_session_declare_lint() {
    let output = run_dylint_on_named_macro_fixture(
        "fake_rustc_session_declare",
        "rustc_session",
        FAKE_RUSTC_SESSION_MANIFEST,
        FIXTURE_FAKE_RUSTC_SESSION_HELPER,
        FAKE_RUSTC_SESSION_CONSUMER_MANIFEST,
        FIXTURE_FAKE_SESSION_CONSUMER_DECLARE,
    );
    assert_dylint_rejects(
        &output,
        "BYPASS_ATTR_CONTEXT",
        "`#[allow]` injected by a path-dependency crate named rustc_session through a declare_lint-shaped macro",
    );
    assert!(
        !output_contains(&output, "BYPASS_PUB_ALLOW"),
        "BYPASS_PUB_ALLOW must not fire when #[allow] comes from macro expansion:\n{}",
        combined_output(&output)
    );
}

const FIXTURE_PROC_MACRO_HELPER_DERIVE_INJECT_ALLOW: &str = r#"
extern crate proc_macro;

use proc_macro::TokenStream;
use std::str::FromStr;

#[proc_macro_derive(InjectAllow)]
pub fn derive_inject_allow(_item: TokenStream) -> TokenStream {
    TokenStream::from_str(
        "pub struct GeneratedHelper; \
         impl GeneratedHelper { #[allow(dead_code)] pub fn generated_method(&self) {} } \
         pub trait GeneratedTrait { #[allow(dead_code)] fn generated_trait_method(&self) {} }",
    )
    .unwrap_or_else(|_| TokenStream::new())
}
"#;

const FIXTURE_PROC_MACRO_CONSUMER_EXTERNAL_DERIVE: &str = r#"
#[derive(allow_shim::InjectAllow)]
pub struct DerivedThing;
"#;

const FIXTURE_LOCAL_GENERATED_ITEM_ALLOW: &str = r#"
macro_rules! generate_api {
    () => {
        pub struct GeneratedApi;

        impl GeneratedApi {
            #[allow(dead_code)]
            pub fn generated_method(&self) {}
        }
    };
}

generate_api!();
"#;

#[test]
fn bypass_attr_context_ignores_external_derive_generated_allow() {
    let output = run_dylint_on_proc_macro_fixture(
        "proc_macro_external_derive",
        FIXTURE_PROC_MACRO_HELPER_DERIVE_INJECT_ALLOW,
        FIXTURE_PROC_MACRO_CONSUMER_EXTERNAL_DERIVE,
    );
    assert!(
        output.status.success(),
        "external derive fixture should pass dylint execution:\n{}",
        combined_output(&output)
    );
    assert!(
        !output_contains(&output, "BYPASS_ATTR_CONTEXT"),
        "BYPASS_ATTR_CONTEXT must not fire on items wholly generated by an external derive:\n{}",
        combined_output(&output)
    );
    assert!(
        !output_contains(&output, "BYPASS_PUB_ALLOW"),
        "BYPASS_PUB_ALLOW must not fire on items wholly generated by an external derive:\n{}",
        combined_output(&output)
    );
}

#[test]
fn bypass_attr_context_detects_locally_generated_item_allow() {
    let output = run_dylint_on_fixture("local_generated_item", FIXTURE_LOCAL_GENERATED_ITEM_ALLOW);
    assert_dylint_rejects(
        &output,
        "BYPASS_ATTR_CONTEXT",
        "`#[allow]` on an item generated by a locally defined macro",
    );
    assert!(
        !output_contains(&output, "BYPASS_PUB_ALLOW"),
        "BYPASS_PUB_ALLOW must not fire when #[allow] comes from macro expansion:\n{}",
        combined_output(&output)
    );
}

#[test]
fn bypass_attr_context_detects_proc_macro_injected_associated_allow() {
    let output = run_dylint_on_proc_macro_fixture(
        "proc_macro_concealed_assoc_fn",
        FIXTURE_PROC_MACRO_HELPER_CONCEAL_ALLOW,
        FIXTURE_PROC_MACRO_CONSUMER_CONCEALED_ASSOC_FN,
    );
    assert_dylint_rejects(
        &output,
        "BYPASS_ATTR_CONTEXT",
        "`#[allow(...)]` injected by proc-macro on pub associated fn",
    );
    assert!(
        !output_contains(&output, "BYPASS_PUB_ALLOW"),
        "BYPASS_PUB_ALLOW must not fire when #[allow(...)] is injected by a proc-macro:\n{}",
        combined_output(&output)
    );
}
