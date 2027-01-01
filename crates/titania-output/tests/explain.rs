use std::collections::HashSet;

use titania_core::{RepairHint, RepairHintClass, catalog_rows};
use titania_output::{OutputError, explain::explain_rule};

const CATALOG: &str = include_str!("../../titania-core/src/finding/repair_catalog.tsv");
const REQUIRED: &[&str] = &[
    "BOUNDED_EXECUTION_UNBOUNDED_LOOP",
    "BOUNDED_EXECUTION_UNBOUNDED_ITERATOR",
    "FUNC_UNWRAP_USED",
    "FUNC_EXPECT_USED",
    "FUNC_UNWRAP_OR",
    "FUNC_NESTING_DEPTH",
    "FUNC_RECURSION_DIRECT",
    "BYPASS_PUB_ALLOW",
    "DYLINT_INFRA_FAILURE",
    "BYPASS_GENERATED_INCLUDE",
    "BYPASS_CARGO_CONFIG_PARENT",
    "BYPASS_CARGO_CONFIG_PARSE_ERROR",
    "BYPASS_CARGO_CONFIG_READ_ERROR",
    "BYPASS_ENV_CARGO_ENCODED_RUSTFLAGS",
    "POLICY_EXCEPTION_EXPIRED",
    "POLICY_EXCEPTION_INVALID_FIELD",
    "POLICY_EXCEPTION_PARSE_ERROR",
    "POLICY_EXCEPTION_MISSING_FIELD",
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
    "PANIC_SURFACE_001",
    "FORBIDDEN_001",
    "DENY_MULTIPLE_VERSIONS",
    "DENY_UNKNOWN_REGISTRY",
    "DENY_UNKNOWN_GIT",
    "DENY_UNKNOWN",
    "DENY_INFRA_FAILURE",
    "SRC_LINE_LIMIT",
    "FN_LINE_LIMIT",
    "SRC_LEN_LEDGER",
    "MUTANTS_RESIDUE",
    "COMPILE_SPLIT",
    "CLIPPY_UNKNOWN",
    "CLIPPY_MALFORMED_OUTPUT",
];

#[test]
fn explain_func_loops_for_returns_catalog_entry() {
    let entry = explain_rule("BOUNDED_EXECUTION_UNBOUNDED_LOOP")
        .expect("BOUNDED_EXECUTION_UNBOUNDED_LOOP exists");
    assert_eq!(entry.rule_id, "BOUNDED_EXECUTION_UNBOUNDED_LOOP");
    assert!(entry.pattern.contains("loop"));
    assert!(entry.pattern.contains("(excluding `while let`)"));
    assert_eq!(entry.repair.as_deref(), Some("RequiresHumanReview"));
    assert!(entry.repair_note.contains("Bound::FiniteInput"));
    assert!(entry.repair_note.contains("Bound::Capped"));
    assert!(entry.repair_note.contains("Bound::ProtocolTerminal"));
    assert_eq!(entry.example_violation, "for item in items { process(item); }");
    assert_eq!(
        entry.example_repair.as_deref(),
        Some("items.iter().for_each(|item| process(item));")
    );
}

#[test]
fn explain_bounded_iterator_returns_catalog_entry() {
    let entry = explain_rule("BOUNDED_EXECUTION_UNBOUNDED_ITERATOR")
        .expect("BOUNDED_EXECUTION_UNBOUNDED_ITERATOR exists");
    assert_eq!(entry.rule_id, "BOUNDED_EXECUTION_UNBOUNDED_ITERATOR");
    assert!(entry.pattern.contains("repeat"));
    assert_eq!(entry.repair.as_deref(), Some("RequiresHumanReview"));
    assert!(entry.example_violation.contains("repeat"));
    assert!(
        entry
            .example_repair
            .as_deref()
            .expect("iterator rule has an example repair")
            .contains("Bound::Capped")
    );
}

#[test]
fn catalog_contains_required_finite_rule_ids() {
    REQUIRED.iter().for_each(|id| assert!(explain_rule(id).is_ok(), "missing {id}"));
}

#[test]
fn explain_assertion_density_gives_release_pre_and_postconditions() {
    let entry = explain_rule("TIGERSTYLE_ASSERTION_DENSITY").expect("assertion density rule");
    assert_eq!(entry.source, "dylint");
    assert_eq!(entry.effect, "Reject");
    assert_eq!(entry.repair.as_deref(), Some("RequiresHumanReview"));
    assert!(entry.pattern.contains("at least 10 lines and at least 4 body statements"));
    assert_eq!(
        entry.description,
        "Rejects functions with fewer than 2 release-active checks. Check preconditions and postconditions with explicit typed error guards."
    );
    assert_eq!(
        RepairHint::for_rule(&entry.rule_id),
        RepairHint::requires_human_review(entry.description.into_owned())
    );
    assert_eq!(entry.repair_note, " — keep runtime assert! out of production code");
    assert_eq!(
        entry.example_violation,
        "a 10-line reserve function with 4 statements and no capacity checks"
    );
    assert_eq!(
        entry.example_repair.as_deref(),
        Some(
            "if size > free { return Err(Full); } let next = used.checked_add(size).ok_or(Overflow)?; if next > capacity { return Err(Full); }"
        )
    );
}

#[test]
fn explain_const_invariant_checks_bounds_at_compile_time_in_the_same_module() {
    let entry = explain_rule("TIGERSTYLE_CONST_INVARIANT").expect("constant invariant rule");
    assert_eq!(entry.source, "dylint");
    assert_eq!(entry.effect, "Reject");
    assert_eq!(entry.repair.as_deref(), Some("RequiresHumanReview"));
    assert_eq!(
        entry.description,
        "Rejects modules without a compile-time invariant. Add const _: () = assert!(...); \
         in the same module to check the bounds."
    );
    assert_eq!(
        RepairHint::for_rule(&entry.rule_id),
        RepairHint::requires_human_review(entry.description.into_owned())
    );
    assert_eq!(entry.repair_note, " — check that the minimum does not exceed the maximum");
    assert_eq!(entry.example_violation, "const MIN_SIZE: usize = 1; const MAX_SIZE: usize = 64;");
    assert_eq!(
        entry.example_repair.as_deref(),
        Some("const _: () = assert!(MIN_SIZE <= MAX_SIZE);")
    );
}

#[test]
fn explain_ownership_type_too_large_is_dylint_owned_with_examples() {
    let entry = explain_rule("OWNERSHIP_TYPE_TOO_LARGE").expect("type walk limit rule exists");
    assert_eq!(entry.source, "dylint");
    assert_eq!(entry.effect, "Reject");
    assert_eq!(entry.repair.as_deref(), Some("RequiresHumanReview"));
    assert_eq!(
        entry.example_violation,
        "struct Report { body: Root }, where Root nests 4161 distinct types"
    );
    assert_eq!(
        entry.example_repair.as_deref(),
        Some("split Root into smaller named types, each well under 4096 nested type nodes")
    );
}

#[test]
fn panic_policy_rules_are_dylint_owned() {
    let entry = explain_rule("HOLZMAN_PANIC_ASSERT").expect("panic rule exists");
    assert_eq!(entry.source, "dylint");
}

#[test]
fn dynamic_clippy_rule_covers_arbitrary_normalized_lint() {
    let entry = explain_rule("CLIPPY_NEEDLESS_BOOL").expect("dynamic clippy rule exists");
    assert_eq!(entry.source, "clippy");
    assert!(entry.pattern.contains("clippy::needless_bool"));
}

#[test]
fn dynamic_rustc_rule_covers_rustc_lints_and_error_codes() {
    let lint = explain_rule("RUSTC_DEAD_CODE").expect("dynamic rustc rule exists");
    assert_eq!(lint.source, "rustc");
    assert_eq!(lint.pattern, "dead_code");
    let error = explain_rule("RUSTC_E0308").expect("dynamic rustc error exists");
    assert_eq!(error.source, "rustc");
    assert_eq!(error.pattern, "E0308");
}

#[test]
fn explain_wildcard_import_has_no_repair_hint() {
    let entry = explain_rule("FUNC_WILDCARD_IMPORT").expect("wildcard rule exists");
    assert_eq!(entry.effect, "Informational");
    assert_eq!(entry.repair, None);
    assert_eq!(entry.example_repair, None);
    assert!(entry.repair_note.is_empty());
}

#[test]
fn required_ids_have_no_duplicates() {
    let mut seen = HashSet::new();
    REQUIRED.iter().for_each(|rule| assert!(seen.insert(rule), "duplicate {rule}"));
}

#[test]
fn catalog_has_no_duplicate_rule_ids() {
    let mut seen = HashSet::new();
    catalog_rule_ids().for_each(|rule| assert!(seen.insert(rule), "duplicate catalog row {rule}"));
}

#[test]
fn explain_unknown_rule_returns_unknown_rule() {
    assert!(matches!(explain_rule("DOES_NOT_EXIST"), Err(OutputError::UnknownRule { .. })));
}
#[test]
fn explain_bypass_env_cargo_home_returns_policy_scan_row() {
    let entry = explain_rule("BYPASS_ENV_CARGO_HOME").expect("BYPASS_ENV_CARGO_HOME exists");
    assert_eq!(entry.rule_id, "BYPASS_ENV_CARGO_HOME");
    assert_eq!(entry.source, "policy-scan");
    assert_eq!(entry.effect, "Reject");
}

#[test]
fn explain_bypass_env_rustup_home_returns_policy_scan_row() {
    let entry = explain_rule("BYPASS_ENV_RUSTUP_HOME").expect("BYPASS_ENV_RUSTUP_HOME exists");
    assert_eq!(entry.rule_id, "BYPASS_ENV_RUSTUP_HOME");
    assert_eq!(entry.source, "policy-scan");
    assert_eq!(entry.effect, "Reject");
}

fn catalog_rule_ids() -> impl Iterator<Item = &'static str> {
    CATALOG
        .lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| line.split('\t').next())
}

#[test]
fn catalog_class_matches_repair_hint_for_rule() {
    for row in catalog_rows() {
        let hint = RepairHint::for_rule(row.rule_id);
        let class_str = hint.class().as_str();
        let entry = explain_rule(row.rule_id)
            .unwrap_or_else(|e| panic!("explain_rule({}) failed: {}", row.rule_id, e));
        let expected_repair = match hint.class() {
            RepairHintClass::None => None,
            _class => Some(class_str),
        };
        assert_eq!(
            entry.repair.as_deref(),
            expected_repair,
            "row {}: explain_rule.repair = {:?}, RepairHint::for_rule().class() = {:?}",
            row.rule_id,
            entry.repair,
            class_str,
        );
        assert!(
            matches!(
                hint.class(),
                RepairHintClass::None
                    | RepairHintClass::Patch
                    | RepairHintClass::UseIteratorPipeline
                    | RepairHintClass::FlattenNesting
                    | RepairHintClass::UseCheckedArithmetic
                    | RepairHintClass::RemoveAllowAttribute
                    | RepairHintClass::ReplaceDependency
                    | RepairHintClass::RequiresHumanReview,
            ),
            "row {} produced an invalid class variant",
            row.rule_id,
        );
    }
}

#[test]
fn for_rule_empty_id_returns_human_review() {
    let hint = RepairHint::for_rule("");
    assert_eq!(hint.class(), RepairHintClass::RequiresHumanReview);
}

#[test]
fn for_rule_unknown_dynamic_id_returns_human_review() {
    let hint = RepairHint::for_rule("CLIPPY_SOMETHING_NOT_IN_CATALOG_XYZ");
    assert_eq!(hint.class(), RepairHintClass::RequiresHumanReview);
}

#[test]
fn curated_examples_are_shown_for_their_rules() {
    let violations = [
        ("BOUNDED_EXECUTION_UNBOUNDED_ITERATOR", "std::iter::repeat(work).map(|job| run(job))"),
        ("OWNERSHIP_ARC_MUTEX", "struct State { shared: Arc<Mutex<Vec<u8>>> }"),
        ("OWNERSHIP_RC_REFCELL", "struct Cache { entries: Rc<RefCell<Vec<u8>>> }"),
        ("OWNERSHIP_CLONE_IN_LOOP", "for item in items { out.push(prefix.clone()); }"),
        ("OWNERSHIP_EXPLICIT_CLONE", "let snapshot = bytes.to_vec();"),
        ("OWNERSHIP_RESOURCE_LEAK", "std::mem::forget(buffer);"),
        ("OWNERSHIP_CLONE_ON_COPY", "let copy = count.clone();"),
        ("AI_LAZY_BOX_DYN_ERROR", "pub fn load() -> Result<Config, Box<dyn std::error::Error>>"),
        ("AI_SILENT_RESULT_DROP", "let _ = std::fs::remove_file(path);"),
    ];
    for (rule_id, expected) in violations {
        let explanation = explain_rule(rule_id).expect("catalog rule");
        assert_eq!(explanation.example_violation, expected, "{rule_id}");
    }
    let repairs = [
        ("OWNERSHIP_EXPLICIT_CLONE", "let snapshot = bytes.as_slice();"),
        ("OWNERSHIP_RESOURCE_LEAK", "drop(buffer);"),
        ("AI_LAZY_BOX_DYN_ERROR", "pub fn load() -> Result<Config, LoadError>"),
        ("AI_SILENT_RESULT_DROP", "std::fs::remove_file(path)?; or match on Err(err)"),
    ];
    for (rule_id, expected) in repairs {
        let explanation = explain_rule(rule_id).expect("catalog rule");
        assert_eq!(explanation.example_repair.as_deref(), Some(expected), "{rule_id}");
    }
}

#[test]
fn dynamic_clippy_rules_need_an_uppercase_suffix() {
    assert_eq!(
        explain_rule("CLIPPY_NEEDLESS_RETURN").expect("clippy").pattern,
        "clippy::needless_return"
    );
    assert!(explain_rule("CLIPPY_").is_err());
    assert!(explain_rule("CLIPPY_needless_return").is_err());
}

#[test]
fn rustc_error_codes_keep_their_case_only_when_well_formed() {
    assert_eq!(explain_rule("RUSTC_E0308").expect("rustc").pattern, "E0308");
    assert_eq!(explain_rule("RUSTC_E12").expect("rustc").pattern, "e12");
    assert_eq!(explain_rule("RUSTC_EABCD").expect("rustc").pattern, "eabcd");
}

#[test]
fn explain_arc_mutex_gives_the_owned_state_repair() {
    let entry = explain_rule("OWNERSHIP_ARC_MUTEX").expect("arc mutex rule exists");
    assert_eq!(
        entry.example_repair.as_deref(),
        Some("pass `&mut State` or route mutations through a typed channel")
    );
}

#[test]
fn explain_rc_refcell_gives_the_explicit_cache_repair() {
    let entry = explain_rule("OWNERSHIP_RC_REFCELL").expect("rc refcell rule exists");
    assert_eq!(
        entry.example_repair.as_deref(),
        Some("pass `&mut Cache` explicitly or split independent owner fields")
    );
}

#[test]
fn explain_clone_in_loop_gives_the_borrow_repair() {
    let entry = explain_rule("OWNERSHIP_CLONE_IN_LOOP").expect("clone in loop rule exists");
    assert_eq!(
        entry.example_repair.as_deref(),
        Some("borrow `&str` / `&[T]` in the loop or consume the input by value")
    );
}

#[test]
fn explain_clone_on_copy_gives_the_plain_copy_repair() {
    let entry = explain_rule("OWNERSHIP_CLONE_ON_COPY").expect("clone on copy rule exists");
    assert_eq!(entry.example_repair.as_deref(), Some("let copy = count;"));
}
