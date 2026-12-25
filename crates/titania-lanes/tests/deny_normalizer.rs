use std::path::Path;

fn fixture_path(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join("deny").join(name)
}

fn read_fixture(name: &str) -> String {
    std::fs::read_to_string(fixture_path(name))
        .unwrap_or_else(|e| panic!("cannot read fixture {name}: {e}"))
}

#[test]
fn deny_normalizer_advisory_fixture_maps_to_advisory_rule() {
    let result =
        titania_lanes::deny_normalizer::normalize_deny_json(&read_fixture("advisory.json"));

    assert_eq!(result.finding_count(), 1, "advisory fixture must yield exactly one finding");

    let f = &result.findings()[0];
    assert_eq!(f.rule().as_str(), "DENY_ADVISORY");
    assert!(
        f.message().contains("vulnerable-crate"),
        "message must reference the advisory package"
    );
    assert!(
        f.message().contains("CVE-2024-1234") || f.message().contains("rustsec-2024-0001"),
        "message must reference the advisory ID or CVE"
    );
    assert!(!f.message().is_empty(), "message must not be empty");
}

#[test]
fn deny_normalizer_license_fixture_maps_to_license_rule() {
    let result = titania_lanes::deny_normalizer::normalize_deny_json(&read_fixture("license.json"));

    assert_eq!(result.finding_count(), 1, "license fixture must yield exactly one finding");

    let f = &result.findings()[0];
    assert_eq!(f.rule().as_str(), "DENY_LICENSE");
    assert!(
        f.message().contains("unlicensed-pkg"),
        "message must reference the license-violating package"
    );
    assert!(
        f.message().contains("WTFPL") || f.message().contains("not in the allow list"),
        "message must reference the disallowed license"
    );
}

#[test]
fn deny_normalizer_banned_crate_fixture_maps_to_banned_crate_rule() {
    let result =
        titania_lanes::deny_normalizer::normalize_deny_json(&read_fixture("banned_crate.json"));

    assert_eq!(result.finding_count(), 1, "banned-crate fixture must yield exactly one finding");

    let f = &result.findings()[0];
    assert_eq!(f.rule().as_str(), "DENY_BANNED_CRATE");
    assert!(f.message().contains("evil-pkg"), "message must reference the banned package");
}

#[test]
fn deny_normalizer_duplicate_versions_fixture_maps_to_multiple_versions_rule() {
    let result = titania_lanes::deny_normalizer::normalize_deny_json(&read_fixture(
        "duplicate_versions.json",
    ));

    assert_eq!(
        result.finding_count(),
        1,
        "duplicate-versions fixture must yield exactly one finding"
    );

    let f = &result.findings()[0];
    assert_eq!(f.rule().as_str(), "DENY_MULTIPLE_VERSIONS");
    assert!(f.message().contains("serde"), "message must reference the duplicated crate");
    assert!(
        f.message().contains("1.0.193") || f.message().contains("1.0.210"),
        "message must reference version numbers"
    );
}

#[test]
fn deny_normalizer_unknown_registry_fixture_maps_to_unknown_registry_rule() {
    let result =
        titania_lanes::deny_normalizer::normalize_deny_json(&read_fixture("unknown_registry.json"));

    assert_eq!(
        result.finding_count(),
        1,
        "unknown-registry fixture must yield exactly one finding"
    );

    let f = &result.findings()[0];
    assert_eq!(f.rule().as_str(), "DENY_UNKNOWN_REGISTRY");
    assert!(
        f.message().contains("packages.evil-registry.io") || f.message().contains("secret-crate"),
        "message must reference the unknown registry URL or package"
    );
}

#[test]
fn deny_normalizer_unknown_git_fixture_maps_to_unknown_git_rule() {
    let result =
        titania_lanes::deny_normalizer::normalize_deny_json(&read_fixture("unknown_git.json"));

    assert_eq!(result.finding_count(), 1, "unknown-git fixture must yield exactly one finding");

    let f = &result.findings()[0];
    assert_eq!(f.rule().as_str(), "DENY_UNKNOWN_GIT");
    assert!(
        f.message().contains("github.com/unknown-org") || f.message().contains("untrusted-crate"),
        "message must reference the unknown git source or package"
    );
}

#[test]
fn deny_normalizer_malformed_fixture_returns_suspicious_failure_not_clean() {
    let result = titania_lanes::deny_normalizer::normalize_deny_json(&read_fixture(
        "malformed_non_json.txt",
    ));

    assert!(
        !result.is_clean(),
        "malformed fixture must produce a suspicious finding, not a clean report"
    );

    assert!(result.render().contains("cargo-deny"), "rendered output should flag the tool name");

    for f in result.findings() {
        assert!(
            !f.rule().as_str().starts_with("DENY_"),
            "malformed input must not produce valid deny findings"
        );
    }
}

#[test]
fn deny_normalizer_missing_binary_returns_infra_failure() {
    let result = titania_lanes::deny_normalizer::deny_missing_binary();

    assert!(!result.is_clean(), "missing binary must not be a clean report");

    assert!(result.render().contains("cargo-deny"), "rendered output should mention cargo-deny");

    let f = &result.findings()[0];
    assert!(
        f.rule().as_str().contains("INFRA") || f.rule().as_str().contains("TOOL"),
        "rule must be an infrastructure failure, got {}",
        f.rule().as_str()
    );
}

#[test]
fn deny_normalizer_clean_fixture_returns_empty_report() {
    let clean_fixture = r#"{"type":"summary","fields":{"advisories":{"errors":0,"helps":0,"notes":0,"warnings":0},"bans":{"errors":0,"helps":0,"notes":0,"warnings":0},"licenses":{"errors":0,"helps":0,"notes":0,"warnings":0},"sources":{"errors":0,"helps":0,"notes":0,"warnings":0}}}"#;

    let result = titania_lanes::deny_normalizer::normalize_deny_json(clean_fixture);

    assert!(result.is_clean(), "clean fixture must produce a clean report");
    assert_eq!(result.finding_count(), 0, "clean fixture must have zero findings");
}

#[test]
fn deny_normalizer_mixed_fixture_contains_all_finding_types() {
    let mixed = r#"{"type":"diagnostic","fields":{"code":"vulnerability","graphs":[],"labels":[{"column":1,"line":1,"message":"vulnerable crate","span":"vuln-pkg 1.0.0"}],"message":"vulnerability: CVE-2024-9999 affects vuln-pkg 1.0.0","severity":"error"}}
{"type":"diagnostic","fields":{"code":"rejected","graphs":[],"labels":[{"column":10,"line":1,"message":"bad license","span":"GPL-3.0"}],"message":"bad-pkg 2.0.0 uses GPL-3.0 which is not allowed","severity":"error"}}
{"type":"diagnostic","fields":{"code":"banned","graphs":[],"labels":[{"column":1,"line":1,"message":"banned","span":"evil 0.1.0"}],"message":"crate evil 0.1.0 is banned","severity":"error"}}
{"type":"diagnostic","fields":{"code":"duplicate","graphs":[],"labels":[{"column":1,"line":1,"message":"dupes","span":"dep 1.0, dep 2.0"}],"message":"dep appears with multiple versions","severity":"warning"}}
{"type":"diagnostic","fields":{"code":"source-not-allowed","graphs":[],"labels":[{"column":1,"line":1,"message":"unknown reg","span":"https://evil.io/"}],"message":"pkg uses unknown registry https://evil.io/","severity":"error"}}
{"type":"summary","fields":{"advisories":{"errors":1,"helps":0,"notes":0,"warnings":0},"bans":{"errors":1,"helps":0,"notes":0,"warnings":0},"licenses":{"errors":1,"helps":0,"notes":0,"warnings":0},"sources":{"errors":1,"helps":0,"notes":0,"warnings":0}},"type":"summary"}"#;

    let result = titania_lanes::deny_normalizer::normalize_deny_json(mixed);

    assert_eq!(result.finding_count(), 5, "mixed fixture must yield exactly five findings");

    let rules: Vec<&str> = result.findings().iter().map(|f| f.rule().as_str()).collect();
    assert!(rules.contains(&"DENY_ADVISORY"), "must contain DENY_ADVISORY");
    assert!(rules.contains(&"DENY_LICENSE"), "must contain DENY_LICENSE");
    assert!(rules.contains(&"DENY_BANNED_CRATE"), "must contain DENY_BANNED_CRATE");
    assert!(rules.contains(&"DENY_MULTIPLE_VERSIONS"), "must contain DENY_MULTIPLE_VERSIONS");
    assert!(rules.contains(&"DENY_UNKNOWN_REGISTRY"), "must contain DENY_UNKNOWN_REGISTRY");
}

fn single(name: &str) -> titania_lanes::Finding {
    let result = titania_lanes::deny_normalizer::normalize_deny_json(&read_fixture(name));
    assert_eq!(result.finding_count(), 1, "{name} must yield exactly one finding");
    result.findings()[0].clone()
}

fn assert_rule_and_dependency(name: &str, rule: &str, krate: &str, version: &str) {
    let f = single(name);
    assert_eq!(f.rule().as_str(), rule, "{name} rule");
    assert_eq!(
        f.dependency().map(|d| (d.name(), d.version())),
        Some((krate, version)),
        "{name} dependency"
    );
    assert_eq!(f.line(), 0, "{name} must not carry a fabricated line");
    assert_eq!(f.path(), "cargo-deny", "{name} must not use label span text as a file path");
}

#[test]
fn captured_cargo_deny_vulnerability_uses_krate_dependency_not_span_path() {
    assert_rule_and_dependency("real_vulnerability.json", "DENY_ADVISORY", "serde_json", "1.0.150");
}

#[test]
fn captured_cargo_deny_yanked_uses_krate_dependency_not_span_path() {
    assert_rule_and_dependency("real_yanked.json", "DENY_ADVISORY", "pin-project-lite", "0.2.17");
}

#[test]
fn license_span_text_is_never_a_file_path() {
    assert_rule_and_dependency("synthetic_license.json", "DENY_LICENSE", "unlicensed-pkg", "0.5.0");
}

#[test]
fn legacy_fixtures_without_krate_graph_derive_dependency_from_span() {
    let f = single("duplicate_versions.json");
    assert_eq!(f.dependency().map(|d| (d.name(), d.version())), Some(("serde", "1.0.193")));
    assert_eq!(f.path(), "cargo-deny");
    assert_eq!(f.line(), 0);
}

#[test]
fn span_without_name_and_version_yields_no_dependency() {
    let f = single("license.json");
    assert_eq!(f.rule().as_str(), "DENY_LICENSE");
    assert_eq!(f.dependency(), None);
    assert_eq!(f.path(), "cargo-deny");
    assert_eq!(f.line(), 0);
}

#[test]
fn duplicate_code_maps_to_multiple_versions() {
    assert_rule_and_dependency(
        "synthetic_duplicate.json",
        "DENY_MULTIPLE_VERSIONS",
        "serde",
        "1.0.193",
    );
}

#[test]
fn source_not_allowed_git_is_unknown_git() {
    assert_rule_and_dependency(
        "synthetic_git_source.json",
        "DENY_UNKNOWN_GIT",
        "untrusted-crate",
        "0.2.0",
    );
}

#[test]
fn source_not_allowed_registry_is_unknown_registry() {
    assert_rule_and_dependency(
        "synthetic_registry_source.json",
        "DENY_UNKNOWN_REGISTRY",
        "secret-crate",
        "0.1.0",
    );
}

#[test]
fn git_source_underspecified_code_is_unknown_git() {
    assert_rule_and_dependency(
        "synthetic_git_underspecified.json",
        "DENY_UNKNOWN_GIT",
        "gitdep",
        "0.1.0",
    );
}

#[test]
fn not_allowed_code_is_banned_crate() {
    assert_rule_and_dependency("synthetic_not_allowed.json", "DENY_BANNED_CRATE", "foo", "1.2.3");
}

#[test]
fn unmapped_codes_remain_deny_unknown() {
    let line = r#"{"type":"diagnostic","fields":{"code":"some-future-code","graphs":[{"Krate":{"name":"x","version":"1.0.0"}}],"labels":[],"message":"m","severity":"error"}}"#;
    let result = titania_lanes::deny_normalizer::normalize_deny_json(line);
    let f = &result.findings()[0];
    assert_eq!(f.rule().as_str(), "DENY_UNKNOWN");
    assert!(!f.is_informational());
}

#[test]
fn unmapped_warning_stays_visible_but_is_informational() {
    let f = single("real_advisory_not_detected.json");
    assert_eq!(f.rule().as_str(), "DENY_UNKNOWN");
    assert!(f.is_informational());
    assert_eq!(f.dependency(), None);
}

#[test]
fn wildcard_code_maps_to_wildcard_dependency_rule() {
    let f = single("synthetic_wildcard.json");
    assert_eq!(f.rule().as_str(), "DENY_WILDCARD_DEPENDENCY");
    assert_eq!(f.dependency().map(|d| (d.name(), d.version())), Some(("wild", "0.1.0")));
    assert!(!f.is_informational());
}

#[test]
fn error_severity_is_reject_and_warning_severity_is_informational() {
    assert!(!single("real_vulnerability.json").is_informational());
    assert!(single("synthetic_duplicate.json").is_informational());
}

#[test]
fn license_span_is_not_treated_as_crate_even_when_it_looks_like_one() {
    let line = r#"{"type":"diagnostic","fields":{"code":"rejected","graphs":[],"labels":[{"column":1,"line":1,"message":"m","span":"GPL 3.0"}],"message":"m","severity":"error"}}"#;
    let result = titania_lanes::deny_normalizer::normalize_deny_json(line);
    assert_eq!(result.findings()[0].dependency(), None);
}

#[test]
fn source_rule_does_not_use_message_substrings() {
    let line = r#"{"type":"diagnostic","fields":{"code":"source-not-allowed","graphs":[],"labels":[{"column":1,"line":1,"message":"m","span":"registry+https://x"}],"message":"detected 'git' source not explicitly allowed","severity":"error"}}"#;
    let result = titania_lanes::deny_normalizer::normalize_deny_json(line);
    assert_eq!(result.findings()[0].rule().as_str(), "DENY_UNKNOWN_REGISTRY");
}

#[test]
fn plain_text_lines_are_ignored_but_broken_json_lines_are_counted() {
    use titania_core::LaneFailure;
    let plain = titania_lanes::deny_normalizer::normalize_deny_json(
        "Fetching advisory database\nadvisories ok\n",
    );
    assert!(plain.is_clean());
    assert_eq!(plain.failure(), None);
    let broken = titania_lanes::deny_normalizer::normalize_deny_json("{\"a\n{\"b\nplain\n");
    assert_eq!(
        broken.failure(),
        Some(&LaneFailure::Suspicious {
            tool: String::from("cargo-deny"),
            evidence: String::from("malformed cargo-deny JSON lines: 2"),
        })
    );
}

#[test]
fn message_text_does_not_override_code_mapping() {
    let line = r#"{"type":"diagnostic","fields":{"code":"future-code","graphs":[],"labels":[],"message":"banned unlicensed duplicate vulnerability","severity":"error"}}"#;
    let result = titania_lanes::deny_normalizer::normalize_deny_json(line);
    assert_eq!(result.findings()[0].rule().as_str(), "DENY_UNKNOWN");
}

#[test]
fn malformed_line_alongside_findings_is_still_surfaced() {
    use titania_core::LaneFailure;
    let result = titania_lanes::deny_normalizer::normalize_deny_json(&read_fixture(
        "malformed_with_finding.txt",
    ));
    assert!(!result.is_clean());
    assert_eq!(result.finding_count(), 1);
    assert_eq!(result.findings()[0].rule().as_str(), "DENY_BANNED_CRATE");
    assert_eq!(
        result.failure(),
        Some(&LaneFailure::Suspicious {
            tool: String::from("cargo-deny"),
            evidence: String::from("malformed cargo-deny JSON lines: 1"),
        })
    );
}

#[test]
fn clean_input_has_no_failure() {
    let result = titania_lanes::deny_normalizer::normalize_deny_json("");
    assert!(result.is_clean());
    assert_eq!(result.failure(), None);
}

#[test]
fn unknown_or_missing_severity_is_a_rejecting_finding() {
    for severity in [r#","severity":"bug""#, r#","severity":"fatal""#, ""] {
        let line = format!(
            r#"{{"type":"diagnostic","fields":{{"code":"banned","labels":[],"message":"m"{severity}}}}}"#
        );
        let result = titania_lanes::deny_normalizer::normalize_deny_json(&line);
        assert_eq!(result.finding_count(), 1, "{line}");
        assert_eq!(result.findings()[0].rule().as_str(), "DENY_BANNED_CRATE");
        assert!(!result.findings()[0].is_informational());
    }
}

#[test]
fn notes_and_log_records_stay_quiet() {
    let lines = "{\"type\":\"diagnostic\",\"fields\":{\"severity\":\"note\"}}\n{\"type\":\"diagnostic\",\"fields\":{\"severity\":\"help\"}}\n{\"type\":\"log\",\"fields\":{\"level\":\"WARN\"}}\n";
    assert!(titania_lanes::deny_normalizer::normalize_deny_json(lines).is_clean());
}

#[test]
fn json_objects_of_an_unknown_shape_are_malformed_output() {
    let lines = "{\"type\":\"surprise\"}\n{}\n{\"type\":\"diagnostic\"}\n";
    let result = titania_lanes::deny_normalizer::normalize_deny_json(lines);
    assert_eq!(
        result.failure(),
        Some(&titania_core::LaneFailure::Suspicious {
            tool: String::from("cargo-deny"),
            evidence: String::from("malformed cargo-deny JSON lines: 3"),
        })
    );
}
