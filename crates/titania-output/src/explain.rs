use std::borrow::Cow;

use titania_core::CatalogRow;

use crate::OutputError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleExplanation {
    pub rule_id: Cow<'static, str>,
    pub description: Cow<'static, str>,
    pub source: Cow<'static, str>,
    pub pattern: Cow<'static, str>,
    pub effect: Cow<'static, str>,
    pub repair: Option<Cow<'static, str>>,
    pub repair_note: Cow<'static, str>,
    pub example_violation: Cow<'static, str>,
    pub example_repair: Option<Cow<'static, str>>,
}

pub fn explain_rule(rule_id: &str) -> Result<RuleExplanation, OutputError> {
    titania_core::catalog_rows()
        .iter()
        .copied()
        .find(|row| row.rule_id == rule_id)
        .map(row_entry)
        .or_else(|| dynamic_clippy_rule(rule_id))
        .or_else(|| dynamic_rustc_rule(rule_id))
        .or_else(|| dynamic_proof_kani_rule(rule_id))
        .or_else(|| dynamic_mutant_rule(rule_id))
        .ok_or_else(|| OutputError::unknown_rule(rule_id))
}

fn is_valid_rule_suffix(suffix: &str) -> bool {
    !suffix.is_empty()
        && suffix
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
}

fn row_entry(row: CatalogRow) -> RuleExplanation {
    let repair = match titania_core::RepairHint::for_rule(row.rule_id).class() {
        titania_core::RepairHintClass::None => None,
        class => Some(Cow::Owned(class.as_str().to_owned())),
    };
    let example_repair = example_repair(row.rule_id, repair.as_deref());
    RuleExplanation {
        rule_id: Cow::Borrowed(row.rule_id),
        source: Cow::Borrowed(row.source),
        effect: Cow::Borrowed(row.effect),
        repair,
        repair_note: repair_note(row.rule_id),
        pattern: Cow::Borrowed(row.pattern),
        description: Cow::Borrowed(row.description),
        example_violation: example_violation(row.rule_id, row.pattern),
        example_repair,
    }
}

fn repair_note(rule_id: &str) -> Cow<'static, str> {
    match rule_id {
        "BOUNDED_EXECUTION_UNBOUNDED_LOOP" => {
            Cow::Borrowed(" — cite Bound::FiniteInput, Bound::Capped, or Bound::ProtocolTerminal")
        }
        "TIGERSTYLE_ASSERTION_DENSITY" => {
            Cow::Borrowed(" — keep runtime assert! out of production code")
        }
        "TIGERSTYLE_CONST_INVARIANT" => {
            Cow::Borrowed(" — check that the minimum does not exceed the maximum")
        }
        _ => Cow::Borrowed(""),
    }
}

fn example_violation(rule_id: &str, pattern: &str) -> Cow<'static, str> {
    match rule_id {
        "BOUNDED_EXECUTION_UNBOUNDED_LOOP" => Cow::Borrowed("for item in items { process(item); }"),
        "BOUNDED_EXECUTION_UNBOUNDED_ITERATOR" => {
            Cow::Borrowed("std::iter::repeat(work).map(|job| run(job))")
        }
        "OWNERSHIP_ARC_MUTEX" => Cow::Borrowed("struct State { shared: Arc<Mutex<Vec<u8>>> }"),
        "OWNERSHIP_RC_REFCELL" => Cow::Borrowed("struct Cache { entries: Rc<RefCell<Vec<u8>>> }"),
        "OWNERSHIP_CLONE_IN_LOOP" => {
            Cow::Borrowed("for item in items { out.push(prefix.clone()); }")
        }
        "OWNERSHIP_EXPLICIT_CLONE" => Cow::Borrowed("let snapshot = bytes.to_vec();"),
        "OWNERSHIP_RESOURCE_LEAK" => Cow::Borrowed("std::mem::forget(buffer);"),
        "OWNERSHIP_CLONE_ON_COPY" => Cow::Borrowed("let copy = count.clone();"),
        "AI_LAZY_BOX_DYN_ERROR" => {
            Cow::Borrowed("pub fn load() -> Result<Config, Box<dyn std::error::Error>>")
        }
        "AI_SILENT_RESULT_DROP" => Cow::Borrowed("let _ = std::fs::remove_file(path);"),
        "OWNERSHIP_TYPE_TOO_LARGE" => {
            Cow::Borrowed("struct Report { body: Root }, where Root nests 4161 distinct types")
        }
        "TIGERSTYLE_ASSERTION_DENSITY" => {
            Cow::Borrowed("a 10-line reserve function with 4 statements and no capacity checks")
        }
        "TIGERSTYLE_CONST_INVARIANT" => {
            Cow::Borrowed("const MIN_SIZE: usize = 1; const MAX_SIZE: usize = 64;")
        }
        "TIGERSTYLE_NONDETERMINISM" => Cow::Borrowed("let now = std::time::Instant::now();"),
        _ => Cow::Owned(format!("code matching `{pattern}`")),
    }
}

fn example_repair(rule_id: &str, repair: Option<&str>) -> Option<Cow<'static, str>> {
    match rule_id {
        "BOUNDED_EXECUTION_UNBOUNDED_LOOP" => {
            Some(Cow::Borrowed("items.iter().for_each(|item| process(item));"))
        }
        "BOUNDED_EXECUTION_UNBOUNDED_ITERATOR" => Some(Cow::Borrowed(
            "std::iter::repeat(work).take(max).map(|job| run(job)) // Bound::Capped + cited test",
        )),
        "OWNERSHIP_ARC_MUTEX" => {
            Some(Cow::Borrowed("pass `&mut State` or route mutations through a typed channel"))
        }
        "OWNERSHIP_RC_REFCELL" => {
            Some(Cow::Borrowed("pass `&mut Cache` explicitly or split independent owner fields"))
        }
        "OWNERSHIP_CLONE_IN_LOOP" => {
            Some(Cow::Borrowed("borrow `&str` / `&[T]` in the loop or consume the input by value"))
        }
        "OWNERSHIP_EXPLICIT_CLONE" => Some(Cow::Borrowed("let snapshot = bytes.as_slice();")),
        "OWNERSHIP_RESOURCE_LEAK" => Some(Cow::Borrowed("drop(buffer);")),
        "OWNERSHIP_CLONE_ON_COPY" => Some(Cow::Borrowed("let copy = count;")),
        "AI_LAZY_BOX_DYN_ERROR" => {
            Some(Cow::Borrowed("pub fn load() -> Result<Config, LoadError>"))
        }
        "AI_SILENT_RESULT_DROP" => {
            Some(Cow::Borrowed("std::fs::remove_file(path)?; or match on Err(err)"))
        }
        "OWNERSHIP_TYPE_TOO_LARGE" => Some(Cow::Borrowed(
            "split Root into smaller named types, each well under 4096 nested type nodes",
        )),
        "TIGERSTYLE_ASSERTION_DENSITY" => Some(Cow::Borrowed(
            "if size > free { return Err(Full); } let next = used.checked_add(size).ok_or(Overflow)?; if next > capacity { return Err(Full); }",
        )),
        "TIGERSTYLE_CONST_INVARIANT" => {
            Some(Cow::Borrowed("const _: () = assert!(MIN_SIZE <= MAX_SIZE);"))
        }
        "TIGERSTYLE_NONDETERMINISM" => Some(Cow::Borrowed("fn tick(now: std::time::Instant)")),
        _ => repair.map(|repair| Cow::Owned(format!("apply `{repair}`"))),
    }
}

fn dynamic_clippy_rule(rule_id: &str) -> Option<RuleExplanation> {
    let lint = rule_id.strip_prefix("CLIPPY_").filter(|lint| is_valid_rule_suffix(lint))?;
    let pattern = format!("clippy::{}", lint.to_ascii_lowercase());
    Some(RuleExplanation {
        rule_id: Cow::Owned(rule_id.to_owned()),
        description: Cow::Owned(format!("Explains reportable Clippy diagnostic `{pattern}`.")),
        source: Cow::Borrowed("clippy"),
        pattern: Cow::Owned(pattern.clone()),
        effect: Cow::Borrowed("Reject"),
        repair: Some(Cow::Borrowed("RequiresHumanReview")),
        repair_note: Cow::Borrowed(""),
        example_violation: Cow::Owned(format!("code triggering `{pattern}`")),
        example_repair: Some(Cow::Borrowed("change the code so Clippy no longer emits the lint")),
    })
}

fn dynamic_rustc_rule(rule_id: &str) -> Option<RuleExplanation> {
    let code = rule_id.strip_prefix("RUSTC_").filter(|code| is_valid_rule_suffix(code))?;
    let pattern = if is_error_code(code) { code.to_owned() } else { code.to_ascii_lowercase() };
    Some(RuleExplanation {
        rule_id: Cow::Owned(rule_id.to_owned()),
        description: Cow::Owned(format!("Explains reportable rustc diagnostic `{pattern}`.")),
        source: Cow::Borrowed("rustc"),
        pattern: Cow::Owned(pattern.clone()),
        effect: Cow::Borrowed("Reject"),
        repair: Some(Cow::Borrowed("RequiresHumanReview")),
        repair_note: Cow::Borrowed(""),
        example_violation: Cow::Owned(format!("code triggering `{pattern}`")),
        example_repair: Some(Cow::Borrowed(
            "change the code so rustc no longer emits the diagnostic",
        )),
    })
}

fn is_error_code(code: &str) -> bool {
    code.strip_prefix('E')
        .is_some_and(|digits| digits.len() == 4 && digits.chars().all(|ch| ch.is_ascii_digit()))
}

fn dynamic_proof_kani_rule(rule_id: &str) -> Option<RuleExplanation> {
    let suffix = rule_id.strip_prefix("PROOF_KANI_").filter(|s| is_valid_rule_suffix(s))?;
    let lower = suffix.to_ascii_lowercase();
    let pattern = format!("kani::{lower}");
    Some(RuleExplanation {
        rule_id: Cow::Owned(rule_id.to_owned()),
        description: Cow::Owned(format!("Per-harness Kani verification verdict for `{lower}`.")),
        source: Cow::Borrowed("kani"),
        pattern: Cow::Owned(pattern),
        effect: Cow::Borrowed("Reject"),
        repair: Some(Cow::Borrowed("RequiresHumanReview")),
        repair_note: Cow::Borrowed(""),
        example_violation: Cow::Owned(format!(
            "Kani harness `{lower}` produced a failing verification verdict."
        )),
        example_repair: Some(Cow::Borrowed(
            "add a regression test or fix the harness contract so the harness verifies",
        )),
    })
}

fn dynamic_mutant_rule(rule_id: &str) -> Option<RuleExplanation> {
    let suffix = rule_id.strip_prefix("MUTANT_SURVIVED_").filter(|s| is_valid_rule_suffix(s))?;
    let pattern = format!("cargo-mutants survivor {suffix}");
    Some(RuleExplanation {
        rule_id: Cow::Owned(rule_id.to_owned()),
        description: Cow::Owned(format!(
            "cargo-mutants survivor `{suffix}` not covered by the mutants baseline."
        )),
        source: Cow::Borrowed("mutants"),
        pattern: Cow::Owned(pattern),
        effect: Cow::Borrowed("Reject"),
        repair: Some(Cow::Borrowed("RequiresHumanReview")),
        repair_note: Cow::Borrowed(""),
        example_violation: Cow::Owned(format!(
            "mutation `{suffix}` survives cargo mutants without a baseline bypass"
        )),
        example_repair: Some(Cow::Borrowed(
            "add a regression test that kills the mutant, or add a mutant-accept/<owner>/<reason>/<expiry> entry to .titania/profiles/strict-ai/mutants.baseline.json",
        )),
    })
}
