use std::path::Path;

use tempfile::TempDir;
use titania_lanes::{Finding, LaneReport, policy_scan::cargo_lints::scan_cargo_lints_weakening};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn write_manifest(dir: &TempDir, name: &str, content: &str) -> std::io::Result<()> {
    let path = dir.path().join(name);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, content)
}

fn scan_manifest(content: &str) -> Result<LaneReport, Box<dyn std::error::Error>> {
    let dir = TempDir::new()?;
    write_manifest(&dir, "Cargo.toml", content)?;
    let mut report = LaneReport::new();
    let found = scan_cargo_lints_weakening(dir.path(), Path::new("Cargo.toml"), &mut report)?;
    assert!(found, "expected at least one lint weakening finding");
    Ok(report)
}

fn assert_one_finding(report: &LaneReport, line: u32, prefix: &str) {
    assert_eq!(report.finding_count(), 1, "expected one finding, got {}", report.render());
    let finding = &report.findings()[0];
    assert_eq!(finding.rule().as_str(), "BYPASS_CARGO_LINTS_WEAKENING");
    assert_eq!(finding.path(), "Cargo.toml");
    assert_eq!(finding.line(), line);
    assert!(finding.message().starts_with(prefix), "unexpected message: {}", finding.message());
}

#[test]
fn clippy_allow_weakenings_emit_typed_findings() -> TestResult {
    let report = scan_manifest("[lints.clippy]\nunwrap_used = \"allow\"\npanic = \"deny\"\n")?;
    assert_one_finding(&report, 2, "clippy.unwrap_used is allow");
    Ok(())
}

#[test]
fn clippy_warn_weakenings_emit_typed_findings() -> TestResult {
    let report = scan_manifest("[lints.clippy]\npedantic = \"warn\"\nunwrap_used = \"deny\"\n")?;
    assert_one_finding(&report, 2, "clippy.pedantic is warn");
    Ok(())
}

#[test]
fn rust_allow_weakenings_emit_typed_findings() -> TestResult {
    let report =
        scan_manifest("[lints.rust]\nunsafe_code = \"allow\"\nunreachable_pub = \"deny\"\n")?;
    assert_one_finding(&report, 2, "rust.unsafe_code is allow");
    Ok(())
}

#[test]
fn multiple_weakened_lints_produce_one_finding_each() -> TestResult {
    let report = scan_manifest(
        "[lints.clippy]\nunwrap_used = \"allow\"\nexpect_used = \"warn\"\npanic = \"deny\"\n",
    )?;
    assert_eq!(report.finding_count(), 2);
    assert!(report.findings()[0].message().starts_with("clippy.unwrap_used is allow"));
    assert_eq!(report.findings()[0].line(), 2);
    assert!(report.findings()[1].message().starts_with("clippy.expect_used is warn"));
    assert_eq!(report.findings()[1].line(), 3);
    Ok(())
}

#[test]
fn must_use_family_weakenings_emit_typed_findings() -> TestResult {
    let report = scan_manifest(
        "[lints.rust]\nunused_must_use = \"allow\"\nunused_results = \"warn\"\nlet_underscore_drop = \"allow\"\n\n[lints.clippy]\nlet_underscore_must_use = \"warn\"\n",
    )?;
    assert_eq!(report.finding_count(), 4);
    assert!(report.findings()[0].message().starts_with("rust.unused_must_use is allow"));
    assert_eq!(report.findings()[0].line(), 2);
    assert!(report.findings()[1].message().starts_with("rust.unused_results is warn"));
    assert_eq!(report.findings()[1].line(), 3);
    assert!(report.findings()[2].message().starts_with("rust.let_underscore_drop is allow"));
    assert_eq!(report.findings()[2].line(), 4);
    assert!(report.findings()[3].message().starts_with("clippy.let_underscore_must_use is warn"));
    assert_eq!(report.findings()[3].line(), 7);
    Ok(())
}

#[test]
fn must_use_family_deny_levels_are_clean() -> TestResult {
    let dir = TempDir::new()?;
    write_manifest(
        &dir,
        "Cargo.toml",
        "[lints.rust]\nunused_must_use = \"deny\"\nunused_results = \"deny\"\nlet_underscore_drop = \"deny\"\n\n[lints.clippy]\nlet_underscore_must_use = \"deny\"\n",
    )?;
    let mut report = LaneReport::new();
    let found = scan_cargo_lints_weakening(dir.path(), Path::new("Cargo.toml"), &mut report)?;
    assert!(!found);
    assert!(report.is_clean());
    Ok(())
}

#[test]
fn required_deny_and_warn_levels_are_clean() -> TestResult {
    let dir = TempDir::new()?;
    write_manifest(
        &dir,
        "Cargo.toml",
        "[lints.clippy]\nunwrap_used = \"deny\"\npanic = \"deny\"\n\n[lints.rust]\ndeprecated = \"warn\"\nunsafe_code = \"forbid\"\n",
    )?;
    let mut report = LaneReport::new();
    let found = scan_cargo_lints_weakening(dir.path(), Path::new("Cargo.toml"), &mut report)?;
    assert!(!found);
    assert!(report.is_clean());
    Ok(())
}
#[test]
fn previously_unguarded_float_arithmetic_weakening_emits_finding() -> TestResult {
    let report = scan_manifest("[lints.clippy]\nfloat_arithmetic = \"allow\"\n")?;
    assert_one_finding(&report, 2, "clippy.float_arithmetic is allow");
    Ok(())
}

#[test]
fn previously_unguarded_nursery_group_weakening_emits_finding() -> TestResult {
    let report = scan_manifest("[lints.clippy]\nnursery = \"warn\"\n")?;
    assert_one_finding(&report, 2, "clippy.nursery is warn");
    Ok(())
}

#[test]
fn previously_unguarded_warnings_group_weakening_emits_finding() -> TestResult {
    let report = scan_manifest("[lints.rust]\nwarnings = \"allow\"\n")?;
    assert_one_finding(&report, 2, "rust.warnings is allow");
    Ok(())
}

#[test]
fn previously_unguarded_rustdoc_bare_urls_weakening_emits_finding() -> TestResult {
    let report = scan_manifest("[lints.rustdoc]\nbare_urls = \"allow\"\n")?;
    assert_one_finding(&report, 2, "rustdoc.bare_urls is allow");
    Ok(())
}

#[test]
fn unsafe_code_deny_is_weaker_than_required_forbid() -> TestResult {
    let report = scan_manifest("[lints.rust]\nunsafe_code = \"deny\"\n")?;
    assert_one_finding(&report, 2, "rust.unsafe_code is deny");
    assert!(
        report.findings()[0].message().contains("required forbid"),
        "unsafe_code finding must name the forbid requirement: {}",
        report.findings()[0].message(),
    );
    Ok(())
}

#[test]
fn stricter_extra_entries_do_not_trip_guard() -> TestResult {
    let dir = TempDir::new()?;
    write_manifest(
        &dir,
        "Cargo.toml",
        "[lints.rust]\nunexpected_cfgs = \"deny\"\nwarnings = \"deny\"\nunsafe_code = \"forbid\"\n\n[lints.clippy]\nlet_underscore_must_use = \"deny\"\nfloat_arithmetic = \"deny\"\n",
    )?;
    let mut report = LaneReport::new();
    let found = scan_cargo_lints_weakening(dir.path(), Path::new("Cargo.toml"), &mut report)?;
    assert!(!found, "stricter extra entries must stay clean, got: {}", report.render());
    assert!(report.is_clean());
    Ok(())
}

#[test]
fn subdirectory_manifest_uses_manifest_path_in_finding() -> TestResult {
    let dir = TempDir::new()?;
    write_manifest(&dir, "crates/foo/Cargo.toml", "[lints.clippy]\nunwrap_used = \"allow\"\n")?;
    let mut report = LaneReport::new();
    let found =
        scan_cargo_lints_weakening(dir.path(), Path::new("crates/foo/Cargo.toml"), &mut report)?;
    assert!(found);
    assert_eq!(report.findings()[0].path(), "crates/foo/Cargo.toml");
    Ok(())
}
#[test]
fn workspace_lints_partial_table_emits_weakening_and_missing_canonical_findings() -> TestResult {
    let report = scan_manifest(
        "[workspace.lints.clippy]\nunwrap_used = { level = \"allow\", priority = -1 }\n",
    )?;
    assert!(
        report
            .findings()
            .iter()
            .any(|f| f.message().contains("workspace.lints.clippy.unwrap_used is allow")),
        "inline-level weakening finding must still fire, got: {}",
        report.render()
    );
    assert!(
        report.findings().iter().any(|f| f.message().contains("canonical lint policy missing")),
        "missing canonical entries must enumerate, got: {}",
        report.render()
    );
    Ok(())
}

#[test]
fn malformed_toml_is_not_a_weakening_finding() -> TestResult {
    let dir = TempDir::new()?;
    write_manifest(&dir, "Cargo.toml", "[lints.clippy]\nunwrap_used\npanic = \"deny\"\n")?;
    let mut report = LaneReport::new();
    let found = scan_cargo_lints_weakening(dir.path(), Path::new("Cargo.toml"), &mut report)?;
    assert!(!found);
    assert!(report.is_clean());
    Ok(())
}

#[test]
fn message_contains_actual_required_and_weakened_terms() -> TestResult {
    let report = scan_manifest("[lints.clippy]\nunwrap_used = \"allow\"\n")?;
    let message = report.findings()[0].message();
    assert!(message.contains("clippy.unwrap_used"));
    assert!(message.contains("allow"));
    assert!(message.contains("deny"));
    assert!(message.contains("weakened"));
    Ok(())
}

#[test]
fn root_manifest_without_workspace_table_is_clean() -> TestResult {
    let dir = TempDir::new()?;
    write_manifest(&dir, "Cargo.toml", "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n")?;
    let mut report = LaneReport::new();
    let found = scan_cargo_lints_weakening(dir.path(), Path::new("Cargo.toml"), &mut report)?;
    assert!(!found, "single-package crate root must stay clean (no applicable classification)");
    assert!(report.is_clean());
    Ok(())
}

#[test]
fn root_manifest_with_empty_workspace_lints_table_emits_missing_canonical_finding() -> TestResult {
    let dir = TempDir::new()?;
    write_manifest(&dir, "Cargo.toml", "[workspace]\n[workspace.lints]\n")?;
    let mut report = LaneReport::new();
    let found = scan_cargo_lints_weakening(dir.path(), Path::new("Cargo.toml"), &mut report)?;
    assert!(found, "expected empty [workspace.lints] to enumerate missing canonical entries");
    let finding = &report.findings()[0];
    assert!(finding.message().contains("canonical lint policy missing"));
    Ok(())
}

#[test]
fn member_manifest_without_lints_table_emits_missing_inheritance_finding() -> TestResult {
    let dir = TempDir::new()?;
    write_manifest(
        &dir,
        "crates/foo/Cargo.toml",
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n",
    )?;
    let mut report = LaneReport::new();
    let found =
        scan_cargo_lints_weakening(dir.path(), Path::new("crates/foo/Cargo.toml"), &mut report)?;
    assert!(found, "expected member manifest without [lints] to emit a finding");
    let finding = &report.findings()[0];
    assert_eq!(finding.rule().as_str(), "BYPASS_CARGO_LINTS_WEAKENING");
    assert_eq!(finding.path(), "crates/foo/Cargo.toml");
    assert_eq!(finding.line(), 0);
    assert!(
        finding.message().contains("workspace = true"),
        "unexpected message: {}",
        finding.message(),
    );
    Ok(())
}

#[test]
fn member_manifest_with_lints_but_no_workspace_true_emits_finding() -> TestResult {
    let dir = TempDir::new()?;
    write_manifest(&dir, "crates/foo/Cargo.toml", "[lints.clippy]\nunwrap_used = \"deny\"\n")?;
    let mut report = LaneReport::new();
    let found =
        scan_cargo_lints_weakening(dir.path(), Path::new("crates/foo/Cargo.toml"), &mut report)?;
    assert!(found, "expected member manifest missing workspace = true to emit a finding");
    let finding = &report.findings()[0];
    assert_eq!(finding.rule().as_str(), "BYPASS_CARGO_LINTS_WEAKENING");
    assert_eq!(finding.path(), "crates/foo/Cargo.toml");
    assert_eq!(finding.line(), 0);
    assert!(finding.message().contains("workspace = true"));
    Ok(())
}

#[test]
fn member_manifest_with_workspace_true_is_clean() -> TestResult {
    let dir = TempDir::new()?;
    write_manifest(
        &dir,
        "crates/foo/Cargo.toml",
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n[lints]\nworkspace = true\n",
    )?;
    let mut report = LaneReport::new();
    let found =
        scan_cargo_lints_weakening(dir.path(), Path::new("crates/foo/Cargo.toml"), &mut report)?;
    assert!(!found, "expected member with [lints] workspace = true to be clean");
    assert!(report.is_clean());
    Ok(())
}

#[test]
fn root_manifest_with_partial_workspace_lints_emits_missing_canonical_finding() -> TestResult {
    let dir = TempDir::new()?;
    write_manifest(
        &dir,
        "Cargo.toml",
        "[workspace]\n[workspace.lints.clippy]\nunwrap_used = \"deny\"\n",
    )?;
    let mut report = LaneReport::new();
    let found = scan_cargo_lints_weakening(dir.path(), Path::new("Cargo.toml"), &mut report)?;
    assert!(found, "partial [workspace.lints] must enumerate missing canonical entries");
    assert!(
        report
            .findings()
            .iter()
            .any(|finding| finding.message().contains("canonical lint policy missing"))
    );
    Ok(())
}

#[test]
fn policy_lint_override_weakens_required_level_and_suppresses_finding() -> TestResult {
    let dir = TempDir::new()?;
    write_manifest(
        &dir,
        "Cargo.toml",
        "[lints.clippy]\nneedless_return = \"allow\"\nunwrap_used = \"deny\"\n",
    )?;

    let profile = titania_policy::parse_profile(concat!(
        "[lints]\n",
        "\"clippy::needless_return\" = \"allow\"\n",
        "\n",
        "[architecture]\n",
        "core_dirs = [\"src/core\"]\n",
        "infra_crates = [\"tokio\"]\n",
    ))
    .expect("valid policy profile");

    let mut report = LaneReport::new();
    let _found =
        titania_lanes::policy_scan::cargo_lints::scan_cargo_lints_weakening_with_overrides(
            dir.path(),
            Path::new("Cargo.toml"),
            Some(&profile.lints),
            &mut report,
        )?;

    assert!(
        report.is_clean(),
        "expected the override to suppress the needless_return weakening, got: {}",
        report.render(),
    );
    Ok(())
}

#[test]
fn policy_lint_override_only_weakens_never_strengthens() -> TestResult {
    let dir = TempDir::new()?;
    write_manifest(
        &dir,
        "Cargo.toml",
        "[lints.clippy]\nunwrap_used = \"deny\"\nneedless_return = \"deny\"\n",
    )?;

    let profile = titania_policy::parse_profile(concat!(
        "[lints]\n",
        "\"clippy::needless_return\" = \"forbid\"\n",
        "\n",
        "[architecture]\n",
        "core_dirs = [\"src/core\"]\n",
        "infra_crates = [\"tokio\"]\n",
    ))
    .expect("valid policy profile");

    let mut report = LaneReport::new();
    let _found =
        titania_lanes::policy_scan::cargo_lints::scan_cargo_lints_weakening_with_overrides(
            dir.path(),
            Path::new("Cargo.toml"),
            Some(&profile.lints),
            &mut report,
        )?;

    assert!(report.is_clean(), "expected clean report, got: {}", report.render());
    Ok(())
}

const CANONICAL_LINT_COUNT: usize = 70;

#[test]
fn empty_workspace_lints_table_enumerates_every_canonical_omission() -> TestResult {
    let dir = TempDir::new()?;
    write_manifest(&dir, "Cargo.toml", "[workspace]\n[workspace.lints]\n")?;
    let mut report = LaneReport::new();
    let found = scan_cargo_lints_weakening(dir.path(), Path::new("Cargo.toml"), &mut report)?;
    assert!(found, "expected empty [workspace.lints] to enumerate missing canonical entries");
    let canonical_findings: Vec<&Finding> = report
        .findings()
        .iter()
        .filter(|finding| finding.message().contains("canonical lint policy missing"))
        .collect();
    assert_eq!(
        canonical_findings.len(),
        CANONICAL_LINT_COUNT,
        "expected one canonical finding per EXPECTED_LEVELS entry, got {} (full report: {})",
        canonical_findings.len(),
        report.render(),
    );
    for finding in &canonical_findings {
        assert_eq!(finding.rule().as_str(), "BYPASS_CARGO_LINTS_WEAKENING");
        assert_eq!(finding.path(), "Cargo.toml");
        assert!(finding.message().contains("does not pin"));
        assert!(
            finding.message().contains("required deny")
                || finding.message().contains("required forbid"),
            "canonical finding must name its required level: {}",
            finding.message(),
        );
    }
    Ok(())
}

#[test]
fn partial_workspace_lints_table_enumerates_every_remaining_canonical_omission() -> TestResult {
    let dir = TempDir::new()?;
    write_manifest(
        &dir,
        "Cargo.toml",
        "[workspace]\n[workspace.lints.clippy]\nunwrap_used = \"deny\"\n",
    )?;
    let mut report = LaneReport::new();
    let found = scan_cargo_lints_weakening(dir.path(), Path::new("Cargo.toml"), &mut report)?;
    assert!(found, "partial [workspace.lints] must enumerate missing canonical entries");
    let canonical_findings: Vec<&Finding> = report
        .findings()
        .iter()
        .filter(|finding| finding.message().contains("canonical lint policy missing"))
        .collect();
    assert_eq!(
        canonical_findings.len(),
        CANONICAL_LINT_COUNT - 1,
        "pinning clippy::unwrap_used must still leave {} canonical omissions, got {} (full report: {})",
        CANONICAL_LINT_COUNT - 1,
        canonical_findings.len(),
        report.render(),
    );
    for finding in &canonical_findings {
        assert!(
            !finding.message().contains("clippy.unwrap_used"),
            "pinned entry must not be reported as missing: {}",
            finding.message(),
        );
    }
    Ok(())
}

const ROOT: &str = include_str!("../../../Cargo.toml");

#[test]
fn release_checks_are_mandatory_even_with_other_profiles_enabled() -> TestResult {
    for (value, problem) in [("", "missing"), ("false", "disabled"), ("'true'", "not a boolean")] {
        let replacement =
            if value.is_empty() { String::new() } else { format!("overflow-checks = {value}") };
        let manifest = ROOT.replace("overflow-checks = true", &replacement);
        let report =
            scan_manifest(&format!("{manifest}\n[profile.test]\noverflow-checks = true\n"))?;
        assert_eq!(report.finding_count(), 1, "{}", report.render());
        let message = report.findings()[0].message();
        assert!(message.contains("[profile.release]"));
        assert!(message.contains(problem));
        assert!(message.contains("overflow-checks = true"));
    }
    Ok(())
}

#[test]
fn release_package_findings_identify_each_disabled_override() -> TestResult {
    let report = scan_manifest(&format!(
        "{ROOT}\n[profile.release.package.cart]\noverflow-checks = false\n[profile.release.package.\"*\"]\noverflow-checks = false\n"
    ))?;
    assert_eq!(report.finding_count(), 2, "{}", report.render());
    for (finding, package) in report.findings().iter().zip(["cart", "\"*\""]) {
        assert!(finding.message().contains(&format!("[profile.release.package.{package}]")));
        assert!(finding.message().contains("overflow-checks = true"));
        assert!(finding.line() > 0);
    }
    Ok(())
}

#[test]
fn release_packages_can_inherit_or_explicitly_enable_checks() -> TestResult {
    let dir = TempDir::new()?;
    let manifest = format!(
        "{ROOT}\n[profile.release.package]\ncart = {{ opt-level = 2 }}\nother = {{ overflow-checks = true }}\n"
    );
    write_manifest(&dir, "Cargo.toml", &manifest)?;
    let mut report = LaneReport::new();
    assert!(
        !scan_cargo_lints_weakening(dir.path(), Path::new("Cargo.toml"), &mut report)?,
        "{}",
        report.render()
    );
    assert!(report.is_clean());
    Ok(())
}

#[test]
fn missing_release_profile_and_inline_override_cannot_bypass_checks() -> TestResult {
    let without_release = ROOT.replace("[profile.release]", "[profile.bench]");
    let report = scan_manifest(&without_release)?;
    assert_one_finding(&report, 0, "[profile.release] overflow-checks is missing");
    let report = scan_manifest(&format!("{ROOT}\npackage.cart = {{ overflow-checks = false }}\n"))?;
    assert_one_finding(&report, 0, "[profile.release.package.cart] overflow-checks is disabled");
    Ok(())
}
