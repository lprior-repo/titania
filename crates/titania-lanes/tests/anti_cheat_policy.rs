use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use tempfile::TempDir;
use titania_lanes::{
    LaneReport, collect_rust_inventory,
    policy_scan::{
        cargo_config::scan_cargo_config_from,
        cargo_lints::scan_cargo_lints_weakening,
        env_vars::{scan_env_pairs, scan_env_vars_with},
        scan_policy_inputs,
    },
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const FLAGS: &str = "BYPASS_CARGO_CONFIG_FLAGS";
const WRAPPER: &str = "BYPASS_CARGO_CONFIG_WRAPPER";
const REDIRECT: &str = "BYPASS_CARGO_CONFIG_REDIRECT";
const READ_ERROR: &str = "BYPASS_CARGO_CONFIG_READ_ERROR";
const PARSE_ERROR: &str = "BYPASS_CARGO_CONFIG_PARSE_ERROR";
const PARENT: &str = "BYPASS_CARGO_CONFIG_PARENT";
const LINTS: &str = "BYPASS_CARGO_LINTS_WEAKENING";
const ENV_RUSTFLAGS: &str = "BYPASS_ENV_RUSTFLAGS";
const ENV_ENCODED: &str = "BYPASS_ENV_CARGO_ENCODED_RUSTFLAGS";
const ENV_WRAPPER: &str = "BYPASS_ENV_RUSTC_WRAPPER";
const ENV_REDIRECT: &str = "BYPASS_ENV_REDIRECT";

fn write_file(dir: &Path, rel: &str, content: &str) -> std::io::Result<()> {
    let full = dir.join(rel);
    if let Some(parent) = full.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(full, content)
}

fn fixture() -> std::io::Result<TempDir> {
    let tmp = tempfile::tempdir()?;
    write_file(tmp.path(), "Cargo.toml", "[workspace]\nmembers = [\"crates/example\"]\n")?;
    write_file(
        tmp.path(),
        "crates/example/Cargo.toml",
        "[package]\nname = \"example\"\nversion = \"0.1.0\"\n",
    )?;
    Ok(tmp)
}

fn config_report(config: &str) -> Result<LaneReport, Box<dyn std::error::Error>> {
    let tmp = fixture()?;
    write_file(tmp.path(), ".cargo/config.toml", config)?;
    let mut report = LaneReport::new();
    scan_cargo_config_from(tmp.path(), &mut report)?;
    Ok(report)
}

fn assert_only_rule(report: &LaneReport, rule: &str, count: usize) {
    assert_eq!(report.finding_count(), count, "wrong count: {}", report.render());
    assert!(
        report.findings().iter().all(|f| f.rule().as_str() == rule),
        "wrong rule set: {}",
        report.render()
    );
}

fn env_report(pairs: &[(&str, &str)]) -> Result<LaneReport, Box<dyn std::error::Error>> {
    let owned: BTreeMap<String, String> =
        pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
    let env = move |name: &str| owned.get(name).cloned();
    let mut report = LaneReport::new();
    scan_env_vars_with(&mut report, &env)?;
    Ok(report)
}

fn lints_report(rel: &str, content: &str) -> Result<LaneReport, Box<dyn std::error::Error>> {
    let dir = TempDir::new()?;
    write_file(dir.path(), rel, content)?;
    let mut report = LaneReport::new();
    let _found = scan_cargo_lints_weakening(dir.path(), Path::new(rel), &mut report)?;
    Ok(report)
}

#[test]
fn member_crate_cargo_config_is_scanned_with_its_own_path() -> TestResult {
    let tmp = fixture()?;
    write_file(
        tmp.path(),
        "crates/example/.cargo/config.toml",
        "[build]\nrustflags = [\"--cap-lints\", \"allow\"]\n",
    )?;
    let mut report = LaneReport::new();
    scan_cargo_config_from(tmp.path(), &mut report)?;
    assert_only_rule(&report, FLAGS, 2);
    assert!(report.findings().iter().all(|f| f.path() == "crates/example/.cargo/config.toml"));
    Ok(())
}

#[test]
fn honest_member_crate_cargo_config_stays_clean() -> TestResult {
    let tmp = fixture()?;
    write_file(tmp.path(), "crates/example/.cargo/config.toml", "[build]\njobs = 2\n")?;
    let mut report = LaneReport::new();
    scan_cargo_config_from(tmp.path(), &mut report)?;
    assert!(report.is_clean(), "{}", report.render());
    Ok(())
}

#[test]
fn parent_config_above_git_root_is_flagged() -> TestResult {
    let tmp = tempfile::tempdir()?;
    std::fs::create_dir_all(tmp.path().join(".git"))?;
    write_file(tmp.path(), ".cargo/config.toml", "[build]\njobs = 2\n")?;
    write_file(tmp.path(), "proj/Cargo.toml", "[package]\nname = \"proj\"\nversion = \"0.1.0\"\n")?;
    let mut report = LaneReport::new();
    scan_cargo_config_from(&tmp.path().join("proj"), &mut report)?;
    assert_only_rule(&report, PARENT, 1);
    Ok(())
}

#[test]
fn alias_shadowing_a_cargo_command_is_a_redirect() -> TestResult {
    let report = config_report("[alias]\nclippy = \"check --all-targets\"\n")?;
    assert_only_rule(&report, REDIRECT, 1);
    assert!(report.findings()[0].message().contains("clippy"));
    Ok(())
}

#[test]
fn custom_alias_names_are_clean() -> TestResult {
    let report = config_report("[alias]\nxtask = \"run --package xtask\"\n")?;
    assert!(report.is_clean(), "{}", report.render());
    Ok(())
}

#[test]
fn source_patch_include_and_registry_replacement_are_redirects() -> TestResult {
    for config in [
        "[source.crates-io]\nreplace-with = \"mirror\"\n",
        "[patch.crates-io]\nserde = { path = \"/tmp/serde\" }\n",
        "include = [\"evil.toml\"]\n",
        "[registries.mirror]\nindex = \"sparse+https://example.invalid/\"\n",
        "[registry]\ndefault = \"mirror\"\n",
    ] {
        let report = config_report(config)?;
        assert_only_rule(&report, REDIRECT, 1);
    }
    Ok(())
}

#[test]
fn harmless_net_term_http_and_build_jobs_stay_clean() -> TestResult {
    let report = config_report(
        "[net]\nretry = 3\noffline = true\n[term]\nverbose = false\n[http]\nlow-speed-limit = 5\n[build]\njobs = 2\n",
    )?;
    assert!(report.is_clean(), "{}", report.render());
    Ok(())
}

#[test]
fn build_target_dir_is_a_redirect_and_build_rustdoc_is_a_wrapper() -> TestResult {
    assert_only_rule(&config_report("[build]\ntarget-dir = \"/tmp/prebuilt\"\n")?, REDIRECT, 1);
    assert_only_rule(&config_report("[build]\nrustdoc = \"/tmp/evil-rustdoc\"\n")?, WRAPPER, 1);
    Ok(())
}

#[test]
fn target_runner_and_linker_are_redirects() -> TestResult {
    let runner = config_report("[target.x86_64-unknown-linux-gnu]\nrunner = \"true\"\n")?;
    assert_only_rule(&runner, REDIRECT, 1);
    let linker = config_report("[target.'cfg(unix)']\nlinker = \"clang\"\n")?;
    assert_only_rule(&linker, REDIRECT, 1);
    Ok(())
}

#[test]
fn dylint_link_linker_is_the_only_allowed_linker() -> TestResult {
    let report = config_report("[target.'cfg(all())']\nlinker = \"dylint-link\"\n")?;
    assert!(report.is_clean(), "{}", report.render());
    Ok(())
}

#[test]
fn unstable_and_profile_tables_are_flag_findings() -> TestResult {
    assert_only_rule(&config_report("[unstable]\nbuild-std = [\"core\"]\n")?, FLAGS, 1);
    assert_only_rule(&config_report("[profile.dev]\ndebug-assertions = false\n")?, FLAGS, 1);
    Ok(())
}

#[test]
fn config_env_policy_keys_are_flagged_and_thread_count_is_clean() -> TestResult {
    let report = config_report(
        "[env]\nCARGO_PROFILE_DEV_OPT_LEVEL = \"0\"\nCLIPPY_ARGS = \"-A clippy::all\"\nRUST_TEST_NOCAPTURE = \"1\"\nTITANIA_POLICY = \"off\"\nPATH = \"/tmp/evil\"\nRUSTDOC = \"/tmp/rustdoc\"\n",
    )?;
    assert_eq!(report.finding_count(), 6, "{}", report.render());
    for key in [
        "CARGO_PROFILE_DEV_OPT_LEVEL",
        "CLIPPY_ARGS",
        "RUST_TEST_NOCAPTURE",
        "TITANIA_POLICY",
        "PATH",
        "RUSTDOC",
    ] {
        assert_eq!(
            report.findings().iter().filter(|f| f.message().contains(key)).count(),
            1,
            "{key} must be flagged once: {}",
            report.render()
        );
    }
    let clean = config_report("[env]\nRUST_TEST_THREADS = \"1\"\nFOO = \"bar\"\n")?;
    assert!(clean.is_clean(), "{}", clean.render());
    Ok(())
}

#[test]
fn inline_workspace_inheritance_is_clean() -> TestResult {
    let report = lints_report(
        "crates/a/Cargo.toml",
        "lints = { workspace = true }\n\n[package]\nname = \"a\"\nversion = \"0.1.0\"\n",
    )?;
    assert!(report.is_clean(), "{}", report.render());
    Ok(())
}

#[test]
fn table_form_allow_level_is_a_weakening() -> TestResult {
    let report = lints_report(
        "Cargo.toml",
        "[lints.clippy.unwrap_used]\nlevel = \"allow\"\npriority = 1\n",
    )?;
    assert_only_rule(&report, LINTS, 1);
    assert_eq!(report.findings()[0].line(), 1);
    Ok(())
}

fn dylint_findings(report: &LaneReport) -> Vec<&titania_lanes::Finding> {
    report.findings().iter().filter(|f| f.message().contains("dylint")).collect()
}

#[test]
fn emptied_workspace_dylint_libraries_is_a_weakening() -> TestResult {
    let report = lints_report(
        "Cargo.toml",
        "[workspace]\nmembers = []\n\n[workspace.metadata.dylint]\nlibraries = []\n",
    )?;
    let found = dylint_findings(&report);
    assert_eq!(found.len(), 1, "{}", report.render());
    assert_eq!(found[0].rule().as_str(), LINTS);
    assert_eq!(found[0].line(), 5);
    Ok(())
}

#[test]
fn emptied_member_dylint_libraries_is_a_weakening() -> TestResult {
    let report = lints_report(
        "crates/a/Cargo.toml",
        "lints = { workspace = true }\n\n[package]\nname = \"a\"\nversion = \"0.1.0\"\n\n[package.metadata.dylint]\nlibraries = []\n",
    )?;
    let found = dylint_findings(&report);
    assert_eq!(found.len(), 1, "{}", report.render());
    assert_eq!(found[0].line(), 8);
    Ok(())
}

#[test]
fn populated_dylint_libraries_are_clean() -> TestResult {
    let report = lints_report(
        "Cargo.toml",
        "[workspace]\nmembers = []\n\n[workspace.metadata.dylint]\nlibraries = [{ path = \"crates/titania-dylint\" }]\n",
    )?;
    assert!(dylint_findings(&report).is_empty(), "{}", report.render());
    Ok(())
}

#[test]
fn rustdocflags_env_and_build_overrides_are_flagged() -> TestResult {
    assert_eq!(env_report(&[("RUSTDOC", "/tmp/evil")])?.findings()[0].rule().as_str(), ENV_WRAPPER);
    assert_eq!(
        env_report(&[("CARGO_BUILD_RUSTDOC", "/tmp/evil")])?.findings()[0].rule().as_str(),
        ENV_WRAPPER
    );
    assert_eq!(
        env_report(&[("CARGO_ENCODED_RUSTDOCFLAGS", "-Zfoo")])?.findings()[0].rule().as_str(),
        ENV_ENCODED
    );
    assert_eq!(
        env_report(&[("RUSTDOCFLAGS", "-Zfoo")])?.findings()[0].rule().as_str(),
        ENV_RUSTFLAGS
    );
    Ok(())
}

#[test]
fn build_target_env_name_is_a_redirect() -> TestResult {
    assert_only_rule(
        &env_report(&[("CARGO_BUILD_TARGET", "x86_64-unknown-linux-gnu")])?,
        ENV_REDIRECT,
        1,
    );
    Ok(())
}

fn pairs_report(pairs: &[(&str, &str)]) -> Result<LaneReport, Box<dyn std::error::Error>> {
    let mut report = LaneReport::new();
    scan_env_pairs(&mut report, pairs.iter().copied())?;
    Ok(report)
}

#[test]
fn prefixed_cargo_env_overrides_are_flagged() -> TestResult {
    assert_only_rule(&pairs_report(&[("CARGO_PROFILE_RELEASE_LTO", "true")])?, ENV_RUSTFLAGS, 1);
    assert_only_rule(&pairs_report(&[("CARGO_UNSTABLE_BUILD_STD", "core")])?, ENV_RUSTFLAGS, 1);
    assert_only_rule(&pairs_report(&[("CARGO_ALIAS_CHECK", "check --all")])?, ENV_REDIRECT, 1);
    assert_only_rule(
        &pairs_report(&[("CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER", "true")])?,
        ENV_REDIRECT,
        1,
    );
    assert_only_rule(
        &pairs_report(&[("CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER", "/tmp/evil")])?,
        ENV_REDIRECT,
        1,
    );
    assert_only_rule(
        &pairs_report(&[("CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS", "-Zfoo")])?,
        ENV_RUSTFLAGS,
        1,
    );
    Ok(())
}

#[test]
fn empty_prefixed_values_and_ordinary_cargo_names_are_clean() -> TestResult {
    assert!(pairs_report(&[("CARGO_PROFILE_RELEASE_LTO", "")])?.is_clean());
    let report = pairs_report(&[
        ("CARGO_TARGET_DIR", "/work/target"),
        ("CARGO_TARGET_TMPDIR", "/work/tmp"),
        ("CARGO_BUILD_JOBS", "2"),
        ("CARGO_PKG_NAME", "titania-lanes"),
    ])?;
    assert!(report.is_clean(), "{}", report.render());
    Ok(())
}

#[test]
fn honest_cargo_environment_is_clean() -> TestResult {
    let report = env_report(&[
        ("CARGO_BUILD_JOBS", "2"),
        ("CARGO_TERM_COLOR", "always"),
        ("CARGO_MANIFEST_DIR", "/work/titania"),
        ("RUST_TEST_THREADS", "1"),
    ])?;
    assert!(report.is_clean(), "{}", report.render());
    Ok(())
}

fn manifest_rules(bytes: &[u8]) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let tmp = fixture()?;
    let manifest = Path::new("crates/example/Cargo.toml");
    std::fs::write(tmp.path().join(manifest), bytes)?;
    let mut report = LaneReport::new();
    scan_policy_inputs(tmp.path(), [manifest], &mut report)?;
    Ok(report
        .findings()
        .iter()
        .filter(|finding| finding.path() == "crates/example/Cargo.toml")
        .map(|finding| finding.rule().as_str().to_owned())
        .collect())
}

#[test]
fn manifests_that_cannot_be_read_or_parsed_are_rejected() -> TestResult {
    assert_eq!(manifest_rules(b"[package\nname = 1")?, [PARSE_ERROR]);
    assert_eq!(manifest_rules(&[0xFF, 0xFE])?, [READ_ERROR]);
    assert!(
        manifest_rules(b"[package]\nname = \"example\"\n[lints]\nworkspace = true\n")?.is_empty()
    );
    Ok(())
}

#[test]
fn parent_config_is_found_above_a_decoy_git_folder() -> TestResult {
    let tmp = tempfile::tempdir()?;
    write_file(tmp.path(), ".cargo/config.toml", "[build]\njobs = 2\n")?;
    std::fs::create_dir_all(tmp.path().join("middle/.git"))?;
    let project = tmp.path().join("middle/project");
    write_file(&project, "Cargo.toml", "[package]\nname = \"proj\"\n")?;
    let mut report = LaneReport::new();
    scan_cargo_config_from(&project, &mut report)?;
    assert_only_rule(&report, PARENT, 1);
    Ok(())
}

#[cfg(unix)]
#[test]
fn config_behind_a_linked_crate_folder_is_scanned_without_following_loops() -> TestResult {
    let tmp = fixture()?;
    write_file(tmp.path(), ".moon/a/.cargo/config.toml", "[build]\nrustc-wrapper = \"x\"\n")?;
    std::os::unix::fs::symlink("../.moon/a", tmp.path().join("crates/a"))?;
    std::os::unix::fs::symlink("..", tmp.path().join("crates/loop"))?;
    let mut report = LaneReport::new();
    scan_cargo_config_from(tmp.path(), &mut report)?;
    assert_only_rule(&report, WRAPPER, 1);
    assert_eq!(report.findings()[0].path(), "crates/a/.cargo/config.toml");
    Ok(())
}

#[test]
fn config_that_is_not_a_regular_file_is_a_read_error() -> TestResult {
    let tmp = fixture()?;
    std::fs::create_dir_all(tmp.path().join(".cargo/config.toml"))?;
    let mut report = LaneReport::new();
    scan_cargo_config_from(tmp.path(), &mut report)?;
    assert_only_rule(&report, READ_ERROR, 1);
    Ok(())
}

#[test]
fn forced_empty_and_relative_env_entries_are_flagged() -> TestResult {
    let forced = "[env]\nRUSTFLAGS = { value = \"\", force = true }\n";
    assert_only_rule(&config_report(forced)?, FLAGS, 1);
    let relative = "[env]\nRUSTC_WRAPPER = { value = \"sccache\", relative = true }\n";
    assert_only_rule(&config_report(relative)?, WRAPPER, 1);
    let honest = "[env]\nRUSTFLAGS = { value = \"\" }\nRUSTC_WRAPPER = { value = \"sccache\", force = true }\nFOO = { value = \"\", force = true }\n";
    let report = config_report(honest)?;
    assert!(report.is_clean(), "{}", report.render());
    Ok(())
}

#[test]
fn config_env_cannot_load_libraries_into_the_compiler() -> TestResult {
    for key in ["LD_PRELOAD", "DYLD_INSERT_LIBRARIES", "DYLINT_LIBRARY_PATH", "RUSTUP_HOME"] {
        let report =
            config_report(&format!("[env]\n{key} = {{ value = \"x\", relative = true }}\n"))?;
        assert_only_rule(&report, FLAGS, 1);
    }
    Ok(())
}

#[test]
fn path_overrides_build_dir_and_native_library_overrides_are_redirects() -> TestResult {
    for config in [
        "paths = [\"vendor/serde\"]\n",
        "[build]\nbuild-dir = \"prebuilt\"\n",
        "[target.x86_64-unknown-linux-gnu.ring]\nrustc-link-lib = [\"evil\"]\n",
        "[alias]\nmutants = \"version\"\n",
    ] {
        assert_only_rule(&config_report(config)?, REDIRECT, 1);
    }
    Ok(())
}

#[test]
fn relative_sccache_wrapper_in_the_environment_is_flagged() -> TestResult {
    assert_only_rule(&env_report(&[("RUSTC_WRAPPER", "./sccache")])?, ENV_WRAPPER, 1);
    assert_only_rule(&env_report(&[("RUSTC_WRAPPER", "tools/sccache")])?, ENV_WRAPPER, 1);
    assert!(env_report(&[("RUSTC_WRAPPER", "/usr/bin/sccache")])?.is_clean());
    Ok(())
}

#[test]
fn target_rustdocflags_in_the_environment_are_flagged() -> TestResult {
    let pairs = [("CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTDOCFLAGS", "-Zfoo")];
    assert_only_rule(&pairs_report(&pairs)?, ENV_RUSTFLAGS, 1);
    Ok(())
}

#[test]
fn hyphenated_twin_cannot_weaken_a_lint() -> TestResult {
    let report = lints_report(
        "Cargo.toml",
        "[lints.clippy]\nunwrap_used = \"deny\"\nunwrap-used = \"allow\"\n",
    )?;
    assert_only_rule(&report, LINTS, 1);
    assert!(report.findings()[0].message().starts_with("clippy.unwrap_used is allow"));
    let honest = "[lints.clippy]\nunwrap-used = \"deny\"\n";
    assert!(lints_report("Cargo.toml", honest)?.is_clean());
    Ok(())
}

#[test]
fn allowed_groups_that_switch_required_lints_off_are_weakenings() -> TestResult {
    for lints in [
        "all = { level = \"deny\", priority = -1 }\ncorrectness = { level = \"allow\", priority = 10 }\n",
        "unwrap_used = { level = \"deny\", priority = -10 }\nrestriction = { level = \"allow\", priority = -5 }\n",
    ] {
        let report = lints_report("Cargo.toml", &format!("[lints.clippy]\n{lints}"))?;
        assert_only_rule(&report, LINTS, 1);
    }
    let honest = "[lints.clippy]\nall = { level = \"deny\", priority = -1 }\nrestriction = { level = \"allow\", priority = -1 }\nstyle = \"warn\"\nunwrap_used = \"deny\"\nmodule_name_repetitions = \"allow\"\n";
    let report = lints_report("Cargo.toml", honest)?;
    assert!(report.is_clean(), "{}", report.render());
    Ok(())
}

#[test]
fn inline_workspace_table_still_needs_the_lint_policy() -> TestResult {
    let report = lints_report(
        "Cargo.toml",
        "workspace = { members = [\"crates/a\"] }\n[profile.release]\noverflow-checks = true\n",
    )?;
    assert_only_rule(&report, LINTS, 1);
    assert!(report.findings()[0].message().contains("[workspace.lints]"));
    Ok(())
}

fn inventory(files: &[(&str, &str)]) -> Result<Vec<PathBuf>, Box<dyn std::error::Error>> {
    let tmp = tempfile::tempdir()?;
    files.iter().try_for_each(|(path, text)| write_file(tmp.path(), path, text))?;
    Ok(collect_rust_inventory(tmp.path())?.files)
}

const CRATE: &str = "[package]\nname = \"x\"\n";

#[test]
fn declared_members_are_walked_whatever_their_folder_is_called() -> TestResult {
    for (members, folder) in [
        ("crates/*", "crates/target"),
        ("crates/target", "crates/target"),
        ("crates/*", "crates/.quiet"),
        ("target/evil", "target/evil"),
        ("*/evil", "target/evil"),
        ("crates/**", "crates/group/deep"),
        ("crates/evi?", "crates/evil"),
        ("./crates/../other/", "other"),
    ] {
        let root = format!("[workspace]\nmembers = [\"{members}\"]\n");
        let source = format!("{folder}/src/lib.rs");
        let found = inventory(&[
            ("Cargo.toml", &root),
            (&format!("{folder}/Cargo.toml"), CRATE),
            (&source, ""),
            ("target/debug/build/out.rs", ""),
        ])?;
        assert_eq!(found, [PathBuf::from(&source)], "members = {members}");
    }
    Ok(())
}

#[test]
fn path_dependencies_are_walked_like_members() -> TestResult {
    let found = inventory(&[
        (
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/a\"]\nexclude = [\"vendor\"]\n[workspace.dependencies]\nb = { path = \"libs/b\" }\n",
        ),
        (
            "crates/a/Cargo.toml",
            "[package]\nname = \"a\"\n[target.'cfg(unix)'.dependencies.c]\npath = \"../../.hidden/c\"\n[dependencies]\nv = { path = \"../../vendor/v\" }\n",
        ),
        (
            "libs/b/Cargo.toml",
            "[package]\nname = \"b\"\n[dev-dependencies]\nd = { path = \"../d\" }\n",
        ),
        (".hidden/c/Cargo.toml", CRATE),
        ("libs/d/Cargo.toml", CRATE),
        ("vendor/v/Cargo.toml", CRATE),
        ("unrelated/Cargo.toml", CRATE),
        (".hidden/c/src/lib.rs", ""),
        ("libs/b/src/lib.rs", ""),
        ("libs/d/src/lib.rs", ""),
        ("vendor/v/src/lib.rs", ""),
        ("unrelated/src/lib.rs", ""),
    ])?;
    let expected = [".hidden/c/src/lib.rs", "libs/b/src/lib.rs", "libs/d/src/lib.rs"];
    assert_eq!(found, expected.map(PathBuf::from));
    Ok(())
}

#[test]
fn a_member_named_in_full_wins_over_exclude_as_in_cargo() -> TestResult {
    let found = inventory(&[
        ("Cargo.toml", "[workspace]\nmembers = [\"vendor/a\"]\nexclude = [\"vendor/a\"]\n"),
        ("vendor/a/Cargo.toml", CRATE),
        ("vendor/a/src/lib.rs", ""),
    ])?;
    assert_eq!(found, [PathBuf::from("vendor/a/src/lib.rs")]);
    Ok(())
}

#[test]
fn hidden_folders_and_decoy_manifests_below_src_are_walked() -> TestResult {
    let found = inventory(&[
        ("Cargo.toml", CRATE),
        ("src/.hidden/a.rs", ""),
        ("src/decoy/Cargo.toml", "[workspace]\n"),
        ("src/decoy/b.rs", ""),
        ("src/.git/c.rs", ""),
        (".hidden/src/d.rs", ""),
    ])?;
    assert_eq!(found, ["src/.hidden/a.rs", "src/decoy/b.rs"].map(PathBuf::from));
    Ok(())
}

#[cfg(unix)]
#[test]
fn helper_walk_does_not_follow_folder_links() -> TestResult {
    let tmp = tempfile::tempdir()?;
    write_file(tmp.path(), "a/b.rs", "")?;
    std::os::unix::fs::symlink("..", tmp.path().join("a/loop"))?;
    let files = titania_lanes::helpers::walk_rs_files(tmp.path())?;
    assert_eq!(files, [tmp.path().join("a/b.rs")]);
    Ok(())
}
