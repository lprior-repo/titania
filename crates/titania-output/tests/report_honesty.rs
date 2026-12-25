use serde_json::{Value, json};
use titania_core::ReportKind;
use titania_output::{
    baseline::{
        BaselineEntry, BaselineError, BaselineFile, check_value_against_baseline,
        compute_baseline_digest, create_baseline_from_value, parse_and_verify_baseline,
        render_baseline_json,
    },
    checkstyle::{render_checkstyle_from_report_json, render_checkstyle_value},
    codeclimate::{build_codeclimate_issues, render_codeclimate_from_report_json},
    csv_export::{render_csv_from_report_json, render_csv_value},
    diff::{diff_report_values, render_diff_human, render_diff_markdown},
    explain::explain_rule,
    github::{render_github_from_report_json, render_github_value},
    html_report::{render_html_from_report_json, render_html_value},
    junit::{render_junit_from_report_json, render_junit_value},
    markdown::{render_markdown_from_report_json, render_markdown_value},
    merge::merge_report_values,
    sarif::{build_sarif_log, render_sarif_from_report_json},
    stats::{compute_report_stats, render_stats_human},
    trends::{analyze_trend_values, render_trend_markdown},
    verify_receipt::{ReceiptExpectations, verify_pass_report, verify_receipt_value},
};

fn finding(message: &str) -> Value {
    json!({
        "lane": "AstGrep",
        "rule_id": "BYPASS_ALLOW_ATTR",
        "effect": "Reject",
        "location": { "Span": { "file": "src/a.rs", "line_start": 4, "col_start": 2, "line_end": 4, "col_end": 9 } },
        "message": message
    })
}

fn dependency_finding(name: &str) -> Value {
    json!({
        "lane": "Deny",
        "rule_id": "DENY_ADVISORY",
        "effect": "Reject",
        "location": { "Dependency": { "crate_name": name, "version": "1.0.0" } },
        "message": "unmaintained"
    })
}

fn reject(findings: &Value, per_lane: &Value) -> Value {
    json!({ "variant": "Reject", "code_findings": findings, "gate_failures": [], "per_lane": per_lane })
}

fn problem_counts(report: &Value) -> [usize; 6] {
    let sarif = build_sarif_log(report, "1.0.0");
    [
        render_github_value(report).matches("::error").count(),
        build_codeclimate_issues(report).len(),
        render_checkstyle_value(report).matches("severity=\"error\"").count(),
        render_csv_value(report).lines().count().saturating_sub(1),
        sarif.runs[0].results.len(),
        render_junit_value(report).matches("<failure ").count()
            + render_junit_value(report).matches("<error ").count(),
    ]
}

#[test]
fn every_renderer_shows_findings_and_failures_whatever_the_variant_says() {
    for variant in ["Pass", "PolicyError", "InputError"] {
        let report = json!({
            "variant": variant,
            "code_findings": [finding("one")],
            "gate_failures": [{ "InfraFailure": { "tool": "cargo", "reason": "boom" } }],
            "per_lane": [],
            "diagnostics": []
        });
        assert_eq!(problem_counts(&report), [2; 6], "{variant}");
        assert!(!build_sarif_log(&report, "1").runs[0].invocations[0].execution_successful);
        assert!(render_html_value(&report).contains("<span class=\"badge reject\">"), "{variant}");
        assert!(render_markdown_value(&report).contains("### Findings (1)"), "{variant}");
    }
}

#[test]
fn every_renderer_flags_an_unknown_variant_and_a_wrong_field() {
    let unreadable = [
        json!({ "variant": "Bogus" }),
        json!({}),
        json!([1]),
        json!({ "variant": "Pass", "per_lane": {} }),
        json!({ "variant": "Reject", "gate_failures": "compile failed" }),
    ];
    for report in unreadable {
        assert_eq!(problem_counts(&report), [1; 6], "{report}");
        assert!(render_markdown_value(&report).contains("### Diagnostics (1)"), "{report}");
        assert!(render_html_value(&report).contains("<h2>Diagnostics</h2>"), "{report}");
    }
}

#[test]
fn a_pass_with_a_failing_lane_is_not_rendered_clean() {
    let report = json!({
        "variant": "Pass",
        "per_lane": [
            { "lane": "Fmt", "outcome": { "Failed": { "InfraFailure": { "tool": "rustfmt", "reason": "crash" } } } },
            { "lane": "AstGrep", "outcome": { "Findings": [finding("hidden")] } }
        ]
    });
    assert_eq!(problem_counts(&report), [2; 6]);
}

#[test]
fn an_honest_pass_is_rendered_clean_by_every_renderer() {
    let mut note = finding("only a note");
    note["effect"] = json!("Informational");
    let report = json!({
        "variant": "Pass",
        "receipt": {},
        "per_lane": [
            { "lane": "Fmt", "outcome": { "Clean": { "evidence": {} } } },
            { "lane": "Deny", "outcome": { "Skipped": "NotApplicable" } },
            { "lane": "AstGrep", "outcome": { "Findings": [note] } }
        ]
    });
    assert_eq!(problem_counts(&report), [0; 6]);
    assert_eq!(render_github_value(&report), "");
    assert!(build_sarif_log(&report, "1").runs[0].invocations[0].execution_successful);
    assert!(render_html_value(&report).contains("<span class=\"badge pass\">Pass</span>"));
}

#[test]
fn json_renderers_refuse_text_that_is_not_a_report() {
    for raw in [r#"{"variant":"Bogus"}"#, r#"{"variant":"Reject"}"#, "[]"] {
        let results = [
            render_github_from_report_json(raw).map_err(|error| error.to_string()),
            render_codeclimate_from_report_json(raw).map_err(|error| error.to_string()),
            render_checkstyle_from_report_json(raw).map_err(|error| error.to_string()),
            render_csv_from_report_json(raw).map_err(|error| error.to_string()),
            render_sarif_from_report_json(raw, "1").map_err(|error| error.to_string()),
            render_junit_from_report_json(raw).map_err(|error| error.to_string()),
            render_html_from_report_json(raw).map_err(|error| error.to_string()),
            render_markdown_from_report_json(raw).map_err(|error| error.to_string()),
        ];
        for result in results {
            let message = result.expect_err("not a report");
            assert!(message.contains("not a Titania report"), "{message}");
        }
    }
}

#[test]
fn junit_shows_a_finding_that_no_lane_lists_and_an_unreadable_outcome() {
    let listed = finding("listed");
    let report = json!({
        "variant": "Reject",
        "code_findings": [listed, finding("orphan")],
        "gate_failures": [],
        "per_lane": [
            { "lane": "AstGrep", "outcome": { "Findings": [listed] } },
            { "lane": "Clippy" },
            { "lane": "Dylint", "outcome": { "Findings": "none" } }
        ]
    });
    let xml = render_junit_value(&report);
    assert!(xml.contains("tests=\"4\" failures=\"2\" errors=\"2\""), "{xml}");
    assert!(xml.contains("classname=\"titania.finding\" name=\"BYPASS_ALLOW_ATTR\""), "{xml}");
    assert_eq!(compute_report_stats(&report).lane_statuses["Clippy"], "Unknown");
}

#[test]
fn merging_an_unknown_variant_is_an_error_and_not_a_pass() {
    let pass = json!({ "variant": "Pass", "per_lane": [] });
    let error = merge_report_values(&[pass, json!({ "variant": "Rejected" })]).expect_err("merge");
    assert!(error.to_string().starts_with("merge input at index 1: "), "{error}");
}

#[test]
fn a_baseline_check_does_not_pass_while_a_lane_still_fails() {
    let known = finding("known");
    let baseline = create_baseline_from_value(&reject(&json!([known]), &json!([])));
    let lanes = [
        json!([{ "lane": "Clippy", "outcome": { "Failed": { "InfraFailure": { "tool": "x", "reason": "y" } } } }]),
        json!([{ "lane": "AstGrep", "outcome": { "Findings": [known, finding("only in the lane")] } }]),
    ];
    for per_lane in lanes {
        let checked = check_value_against_baseline(&baseline, &reject(&json!([known]), &per_lane));
        assert_eq!(checked.filtered_report["variant"], "Reject", "{per_lane}");
        assert_eq!(checked.fail_on_new_outcome(), ReportKind::Reject, "{per_lane}");
    }
}

#[test]
fn a_baselined_pass_carries_neither_known_findings_nor_a_receipt() {
    let known = finding("known");
    let per_lane = json!([{ "lane": "AstGrep", "outcome": { "Findings": [known] } }]);
    let mut report = reject(&json!([known]), &per_lane);
    report["receipt"] = json!({ "scope": "Edit" });
    let baseline = create_baseline_from_value(&report);
    let checked = check_value_against_baseline(&baseline, &report);
    assert_eq!(checked.filtered_report["variant"], "Pass");
    assert_eq!(checked.filtered_report["per_lane"][0]["outcome"]["Findings"], json!([]));
    assert_eq!(checked.filtered_report.get("receipt"), None);
    assert_eq!(problem_counts(&checked.filtered_report), [0; 6]);
}

fn signed(entries: Vec<BaselineEntry>, total: usize) -> String {
    let file = BaselineFile {
        schema: String::from("titania-baseline-v1"),
        digest: compute_baseline_digest(&entries),
        total,
        entries,
    };
    render_baseline_json(&file).expect("baseline json")
}

fn entry(hex: char, rule: &str, file: &str) -> BaselineEntry {
    BaselineEntry {
        fingerprint: String::from(hex).repeat(64),
        rule_id: rule.to_owned(),
        lane: String::from("Clippy"),
        file: file.to_owned(),
    }
}

#[test]
fn a_baseline_with_a_wrong_total_repeats_or_ambiguous_fields_is_refused() {
    let split = compute_baseline_digest(&[entry('a', "R", "x|y")]);
    let shifted = BaselineEntry { lane: String::from("Clippy|x"), ..entry('a', "R", "y") };
    assert_eq!(split, compute_baseline_digest(&[shifted.clone()]));
    let bad = [
        signed(vec![entry('a', "R", "f")], 2),
        signed(vec![entry('a', "R", "f"), entry('a', "R", "f")], 2),
        signed(vec![entry('b', "R", "f"), entry('a', "R", "f")], 2),
        signed(vec![shifted], 1),
        signed(vec![entry('a', "R", "f\ng")], 1),
        signed(vec![entry('z', "R", "f")], 1),
    ];
    for raw in bad {
        let refused = parse_and_verify_baseline(&raw);
        assert!(matches!(refused, Err(BaselineError::Malformed(_))), "{raw}");
    }
    let good = signed(vec![entry('a', "R", "x|y"), entry('b', "R", "f")], 2);
    assert_eq!(parse_and_verify_baseline(&good).expect("good baseline").total, 2);
}

#[test]
fn findings_about_two_dependencies_are_two_findings() {
    let foo = reject(&json!([dependency_finding("foo")]), &json!([]));
    let bar = reject(&json!([dependency_finding("bar")]), &json!([]));
    let checked = check_value_against_baseline(&create_baseline_from_value(&foo), &bar);
    assert_eq!(checked.summary.new_count, 1);
    let diff = diff_report_values(&foo, &bar);
    assert_eq!(diff.unchanged_findings, 0);
    assert_eq!(diff.added_findings[0].location, "bar@1.0.0");
}

fn pass_report(per_lane: Option<&[&str]>) -> Value {
    let hex = "a".repeat(64);
    let lanes = ["Fmt", "Compile", "Clippy", "AstGrep", "Dylint", "PanicScan", "PolicyScan"];
    let receipts: Vec<Value> = lanes
        .iter()
        .map(|lane| json!({ "lane": lane, "evidence_digest": hex, "clean": true }))
        .collect();
    let mut report = json!({ "variant": "Pass", "receipt": {
        "schema_version": 1, "scope": "Edit", "source_digest": hex, "policy_digest": hex,
        "toolchain_digest": hex, "cargo_lock_digest": hex, "lanes": receipts
    } });
    if let Some(names) = per_lane {
        report["per_lane"] = names
            .iter()
            .map(|lane| json!({ "lane": lane, "outcome": { "Skipped": "NotApplicable" } }))
            .collect();
    }
    report
}

#[test]
fn a_stripped_pass_report_does_not_verify() {
    let expectations = ReceiptExpectations::default();
    let stripped = pass_report(None);
    assert!(verify_receipt_value(&stripped, &expectations).valid);
    let checked = verify_pass_report(&stripped, &expectations);
    assert!(!checked.valid);
    assert_eq!(checked.issues, ["Pass report is missing `per_lane`"]);
    let partial = verify_pass_report(&pass_report(Some(&["Fmt"])), &expectations);
    assert_eq!(partial.issues, ["`per_lane` and the receipt list different lanes"]);
    let lanes = ["PolicyScan", "Fmt", "Compile", "Clippy", "AstGrep", "Dylint", "PanicScan"];
    assert!(verify_pass_report(&pass_report(Some(&lanes)), &expectations).valid);
}

#[test]
fn csv_cells_that_start_a_formula_are_defused() {
    let report = reject(&json!([finding("=HYPERLINK(\"http://x\")"), finding("a=b")]), &json!([]));
    let csv = render_csv_value(&report);
    assert!(csv.contains(",\"'=HYPERLINK(\"\"http://x\"\")\"\n"), "{csv}");
    assert!(csv.contains(",a=b\n"), "{csv}");
}

#[test]
fn markdown_output_cannot_be_broken_by_report_text() {
    let hostile = "\\| x | <img src=y> [go](http://x) `c`\nnew";
    let mut report = reject(&json!([finding(hostile)]), &json!([]));
    let escaped = "\\\\\\| x \\| &lt;img src=y&gt; \\[go\\](http://x) 'c' new";
    assert!(render_markdown_value(&report).contains(&format!("| {escaped} |\n")));
    let clean = json!({ "variant": "Pass", "per_lane": [] });
    let diff = diff_report_values(&clean, &report);
    assert!(render_diff_markdown(&diff).contains(&format!("): {escaped}\n")));
    report["variant"] = json!("Reject\n# Passed <b>");
    let heading = render_markdown_value(&report);
    assert!(
        heading.starts_with("## Titania Quality Gate: Reject # Passed &lt;b&gt;\n"),
        "{heading}"
    );
    let trend = analyze_trend_values(&[(String::from("a|b\\"), report)]).expect("trend");
    let table = render_trend_markdown(&trend);
    assert!(table.contains("| `a\\|b\\\\` | Reject # Passed &lt;b&gt; |"), "{table}");
}

#[test]
fn terminal_output_drops_control_and_direction_characters() {
    let report = reject(&json!([finding("x\n\u{1b}[2J\u{202e}y")]), &json!([]));
    let clean = json!({ "variant": "Pass", "per_lane": [] });
    let human = render_diff_human(&diff_report_values(&clean, &report));
    assert!(human.ends_with("  + [BYPASS_ALLOW_ATTR] src/a.rs:4:3: x  [2J y\n"), "{human:?}");
    let mut odd_rule = finding("m");
    odd_rule["rule_id"] = json!("R\nReport variant: Pass");
    let stats = render_stats_human(&compute_report_stats(&reject(&json!([odd_rule]), &json!([]))));
    assert!(stats.contains("  R Report variant: Pass: 1\n"), "{stats}");
    assert!(render_github_value(&report).ends_with("::x%0A [2J y\n"));
}

#[test]
fn sarif_columns_are_one_based_like_the_other_formats() {
    let log = build_sarif_log(&reject(&json!([finding("m")]), &json!([])), "1");
    let place = log.runs[0].results[0].locations[0].physical_location.as_ref().expect("place");
    let region = place.region.as_ref().expect("region");
    assert_eq!((region.start_column, region.end_column), (Some(3), Some(10)));
}

#[test]
fn a_rustc_rule_name_needs_a_valid_suffix() {
    assert!(explain_rule("RUSTC_not a lint").is_err());
    assert!(explain_rule("RUSTC_DEAD_CODE").is_ok());
}
