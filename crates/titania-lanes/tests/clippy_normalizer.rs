use std::path::Path;

fn fixture_path(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join("clippy").join(name)
}

fn read_fixture(name: &str) -> String {
    std::fs::read_to_string(fixture_path(name))
        .unwrap_or_else(|e| panic!("cannot read fixture {name}: {e}"))
}

#[test]
fn clippy_normalizer_unwrap_fixture_maps_to_unwrap_used_rule() {
    let result =
        titania_lanes::clippy_normalizer::normalize_clippy_jsonl(&read_fixture("unwrap.jsonl"));

    assert_eq!(result.finding_count(), 2, "unwrap fixture must yield exactly two findings");

    let f0 = &result.findings()[0];
    assert_eq!(f0.rule().as_str(), "CLIPPY_UNWRAP_USED");
    assert_eq!(f0.path(), "src/lib.rs");
    assert_eq!(f0.line(), 3);
    assert!(f0.message().contains("unwrap"), "message must mention unwrap");

    let f1 = &result.findings()[1];
    assert_eq!(f1.rule().as_str(), "CLIPPY_UNWRAP_USED");
    assert_eq!(f1.path(), "src/lib.rs");
    assert_eq!(f1.line(), 7);
}

#[test]
fn clippy_normalizer_warning_only_fixture_maps_to_typed_rule() {
    let result = titania_lanes::clippy_normalizer::normalize_clippy_jsonl(&read_fixture(
        "warning_only.jsonl",
    ));

    assert_eq!(result.finding_count(), 1, "warning-only fixture must yield exactly one finding");

    let f = &result.findings()[0];
    assert!(
        f.rule().as_str().starts_with("CLIPPY_"),
        "rule must have CLIPPY_ prefix, got {}",
        f.rule().as_str()
    );
    assert_eq!(f.path(), "src/lib.rs");
    assert_eq!(f.line(), 20);
    assert!(
        f.message().contains("too_many_lines") || f.message().contains("too many lines"),
        "message must reference the original lint"
    );
}

#[test]
fn clippy_normalizer_malformed_fixture_returns_suspicious_failure_not_clean() {
    let result = titania_lanes::clippy_normalizer::normalize_clippy_jsonl(&read_fixture(
        "malformed_only.jsonl",
    ));

    assert!(
        !result.is_clean(),
        "malformed fixture must produce a suspicious finding, not a clean report"
    );

    assert!(result.render().contains("cargo clippy"), "rendered output should flag the tool name");

    for f in result.findings() {
        assert!(
            !f.rule().as_str().starts_with("CLIPPY_"),
            "malformed input must not produce valid clippy findings"
        );
    }
}

#[test]
fn clippy_normalizer_unknown_lint_fixture_maps_to_unknown_rule() {
    let result = titania_lanes::clippy_normalizer::normalize_clippy_jsonl(&read_fixture(
        "unknown_lint.jsonl",
    ));

    assert_eq!(result.finding_count(), 1, "unknown-lint fixture must yield exactly one finding");

    let f = &result.findings()[0];
    assert_eq!(f.rule().as_str(), "CLIPPY_UNKNOWN");
    assert_eq!(f.path(), "src/lib.rs");
    assert_eq!(f.line(), 42);
    assert!(f.message().contains("hypothetical_lint"), "message must contain original lint name");
}

#[test]
fn clippy_normalizer_unwrap_fixture_carries_full_primary_span() {
    let result =
        titania_lanes::clippy_normalizer::normalize_clippy_jsonl(&read_fixture("unwrap.jsonl"));

    let span0 = result.findings()[0].span().expect("span present");
    assert_eq!((span0.line_start, span0.col_start, span0.line_end, span0.col_end), (3, 9, 3, 15));
    let span1 = result.findings()[1].span().expect("span present");
    assert_eq!((span1.line_start, span1.col_start, span1.line_end, span1.col_end), (7, 13, 7, 19));
}

#[test]
fn clippy_normalizer_rustc_diagnostics_are_not_clippy_rules() {
    let result = titania_lanes::clippy_normalizer::normalize_clippy_jsonl(&read_fixture(
        "rustc_diagnostics.jsonl",
    ));

    assert_eq!(result.finding_count(), 2);
    assert_eq!(result.findings()[0].rule().as_str(), "RUSTC_DEAD_CODE");
    assert_eq!(result.findings()[1].rule().as_str(), "RUSTC_E0308");
    let span = result.findings()[1].span().expect("span present");
    assert_eq!((span.line_start, span.col_start, span.line_end, span.col_end), (5, 8, 6, 2));
}

#[test]
fn clippy_normalizer_unknown_lint_requires_structured_message_not_rendered_text() {
    let result = titania_lanes::clippy_normalizer::normalize_clippy_jsonl(&read_fixture(
        "quoted_unknown_lint.jsonl",
    ));

    assert_eq!(result.finding_count(), 1);
    assert_eq!(result.findings()[0].rule().as_str(), "CLIPPY_UNWRAP_USED");
}

#[test]
fn clippy_normalizer_malformed_lines_surface_alongside_findings() {
    let result = titania_lanes::clippy_normalizer::normalize_clippy_jsonl(&read_fixture(
        "mixed_malformed.jsonl",
    ));

    assert!(!result.is_clean());
    assert_eq!(result.failure(), None);
    assert_eq!(result.finding_count(), 2);
    assert_eq!(result.findings()[0].rule().as_str(), "CLIPPY_UNWRAP_USED");
    let synthetic = &result.findings()[1];
    assert_eq!(synthetic.rule().as_str(), "CLIPPY_MALFORMED_OUTPUT");
    assert_eq!(
        synthetic.message(),
        "malformed clippy JSON lines: 1 (1-based line numbers: 1; 0 more)"
    );
}

#[test]
fn clippy_normalizer_malformed_only_evidence_lists_one_based_lines() {
    let result = titania_lanes::clippy_normalizer::normalize_clippy_jsonl(&read_fixture(
        "malformed_only.jsonl",
    ));

    assert_eq!(
        result.failure(),
        Some(&titania_core::LaneFailure::Suspicious {
            tool: "cargo clippy".to_owned(),
            evidence: "malformed clippy JSON lines: 4 (1-based line numbers: 1, 2, 3, 4; 0 more)"
                .to_owned(),
        })
    );
}

#[test]
fn clippy_normalizer_maps_unknown_lints_tool_lints_and_codeless_errors() {
    let result =
        titania_lanes::clippy_normalizer::normalize_clippy_jsonl(&read_fixture("tool_lints.jsonl"));

    let rules: Vec<&str> = result.findings().iter().map(|f| f.rule().as_str()).collect();
    assert_eq!(
        rules,
        vec!["RUSTC_UNKNOWN_LINTS", "RUSTDOC_BARE_URLS", "RUSTC_UNKNOWN", "RUSTC_ERROR"]
    );
    assert!(result.findings()[0].message().ends_with("[diagnostic code: unknown_lints]"));
}

#[test]
fn clippy_normalizer_macro_expansion_walks_to_workspace_site() {
    let result = titania_lanes::clippy_normalizer::normalize_clippy_jsonl(&read_fixture(
        "macro_expansion.jsonl",
    ));

    assert_eq!(result.finding_count(), 1);
    let finding = &result.findings()[0];
    assert_eq!(finding.path(), "src/lib.rs");
    assert_eq!(finding.line(), 9);
    let span = finding.span().expect("span present");
    assert_eq!((span.line_start, span.col_start, span.line_end, span.col_end), (9, 4, 9, 20));
}

#[test]
fn clippy_normalizer_finding_repair_equals_catalog_hint() {
    let result =
        titania_lanes::clippy_normalizer::normalize_clippy_jsonl(&read_fixture("unwrap.jsonl"));

    assert_eq!(
        result.findings()[0].repair(),
        &titania_core::RepairHint::requires_human_review(
            "Fix the Clippy lint `unwrap_used` reported as CLIPPY_UNWRAP_USED; rerun the lane for the full diagnostic."
                .to_owned()
        )
    );
}

#[test]
fn clippy_normalizer_empty_output_is_clean() {
    let result = titania_lanes::clippy_normalizer::normalize_clippy_jsonl("");
    assert!(result.is_clean());
    assert_eq!(result.finding_count(), 0);
}

#[test]
fn clippy_normalizer_codeless_warning_is_not_a_rustc_error() {
    let line = r#"{"reason":"compiler-message","message":{"message":"something odd","level":"warning","spans":[]}}"#;
    let result = titania_lanes::clippy_normalizer::normalize_clippy_jsonl(line);
    assert_eq!(result.finding_count(), 0);
    assert!(result.is_clean());
}

#[test]
fn clippy_normalizer_spanless_diagnostic_points_at_the_tool() {
    let line = r#"{"reason":"compiler-message","message":{"message":"cannot build","level":"error","spans":[]}}"#;
    let result = titania_lanes::clippy_normalizer::normalize_clippy_jsonl(line);
    assert_eq!(result.finding_count(), 1);
    let finding = &result.findings()[0];
    assert_eq!(finding.rule().as_str(), "RUSTC_ERROR");
    assert_eq!(finding.path(), "cargo clippy");
    assert_eq!(finding.line(), 0);
}

#[test]
fn clippy_normalizer_does_not_repeat_a_code_already_in_the_message() {
    let line = r#"{"reason":"compiler-message","message":{"message":"lint unknown_lints fired","level":"warning","code":{"code":"unknown_lints"},"spans":[]}}"#;
    let result = titania_lanes::clippy_normalizer::normalize_clippy_jsonl(line);
    assert_eq!(result.finding_count(), 1);
    assert_eq!(result.findings()[0].message(), "lint unknown_lints fired");
}

fn one_message(message: &str, level: &str, spans: &str) -> usize {
    let line = format!(
        r#"{{"reason":"compiler-message","message":{{"message":"{message}","level":{level},"spans":{spans}}}}}"#
    );
    let result = titania_lanes::clippy_normalizer::normalize_clippy_jsonl(&line);
    result.findings().iter().filter(|finding| finding.rule().as_str() == "RUSTC_ERROR").count()
}

#[test]
fn clippy_normalizer_reports_compiler_crashes_and_unknown_levels() {
    assert_eq!(one_message("no entry found", r#""error: internal compiler error""#, "[]"), 1);
    assert_eq!(one_message("odd", r#""bug""#, "[]"), 1);
    assert_eq!(one_message("odd", "null", "[]"), 1);
    for level in [r#""note""#, r#""help""#, r#""failure-note""#, r#""warning""#] {
        assert_eq!(one_message("For more information", level, "[]"), 0, "{level}");
    }
}

#[test]
fn clippy_normalizer_keeps_real_errors_that_quote_a_cargo_summary() {
    let span = r#"[{"is_primary":true,"file_name":"src/lib.rs","line_start":1}]"#;
    let level = r#""error""#;
    assert_eq!(one_message("could not compile `x`", level, "[]"), 0);
    assert_eq!(one_message("could not compile `x`", level, span), 1);
    assert_eq!(one_message("macro could not compile", level, "[]"), 1);
}
