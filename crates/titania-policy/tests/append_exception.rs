use titania_policy::{
    AppendExceptionError, ExceptionError, append_exception_toml, parse_exceptions,
};

const TODAY: &str = "2026-06-01";

const ACTIVE: &str = "[[exceptions]]\nrule_id = \"BYPASS_ALLOW_ATTR\"\npath = \"src/lib.rs\"\nowner = \"alice\"\nreason = \"migration\"\nreview = \"PR-1\"\nexpires_on = \"2099-12-31\"\n";

const ENTRY: &str = "[[exceptions]]\nrule_id = \"BYPASS_UNSAFE_CODE\"\npath = \"src/ffi.rs\"\nowner = \"bob\"\nreason = \"ffi\"\nreview = \"PR-2\"\nexpires_on = \"2026-07-01\"\n";

const EXPIRED: &str = "[[exceptions]]\nrule_id = \"BYPASS_UNSAFE_CODE\"\npath = \"src/old.rs\"\nowner = \"carol\"\nreason = \"old\"\nreview = \"PR-3\"\nexpires_on = \"2020-01-01\"\n";

#[test]
fn appending_to_an_empty_file_yields_just_the_entry() {
    assert_eq!(append_exception_toml("", ENTRY, TODAY), Ok(String::from(ENTRY)));
}

#[test]
fn appending_to_a_valid_file_keeps_it_and_parses_both_entries() {
    let combined = append_exception_toml(ACTIVE, ENTRY, TODAY).expect("valid append");
    assert!(combined.starts_with(ACTIVE), "{combined}");
    assert!(combined.ends_with(ENTRY), "{combined}");
    assert_eq!(parse_exceptions(&combined, TODAY).map(|items| items.len()), Ok(2));
}

#[test]
fn appending_to_a_file_without_trailing_newline_separates_the_tables() {
    let existing = ACTIVE.trim_end_matches('\n');
    let combined = append_exception_toml(existing, ENTRY, TODAY).expect("valid append");
    assert_eq!(combined, format!("{existing}\n\n{ENTRY}"));
}

#[test]
fn a_malformed_existing_file_is_refused() {
    let result = append_exception_toml("exceptions = [\n", ENTRY, TODAY);
    assert!(
        matches!(
            result,
            Err(AppendExceptionError::ExistingFile(ExceptionError::ParseError { .. }))
        ),
        "{result:?}"
    );
}

#[test]
fn an_existing_file_the_gate_would_reject_is_refused() {
    let result = append_exception_toml(EXPIRED, ENTRY, TODAY);
    assert!(
        matches!(
            result,
            Err(AppendExceptionError::ExistingFile(ExceptionError::ExceptionExpired { .. }))
        ),
        "{result:?}"
    );
}

#[test]
fn an_entry_that_conflicts_with_the_existing_document_is_refused() {
    let result = append_exception_toml("exceptions = []\n", ENTRY, TODAY);
    assert!(
        matches!(
            result,
            Err(AppendExceptionError::CombinedFile(ExceptionError::ParseError { .. }))
        ),
        "{result:?}"
    );
}

#[test]
fn an_invalid_entry_is_refused_after_the_existing_file_validates() {
    let result = append_exception_toml(ACTIVE, EXPIRED, TODAY);
    assert!(
        matches!(
            result,
            Err(AppendExceptionError::CombinedFile(ExceptionError::ExceptionExpired { .. }))
        ),
        "{result:?}"
    );
}

#[test]
fn refusals_render_with_the_gate_rule_code() {
    let existing = append_exception_toml(EXPIRED, ENTRY, TODAY).expect_err("expired");
    assert_eq!(
        existing.to_string(),
        "POLICY_EXCEPTION_EXPIRED: existing exceptions file is invalid: exception for rule BYPASS_UNSAFE_CODE expired on 2020-01-01 (today 2026-06-01)"
    );
    let combined = append_exception_toml("exceptions = []\n", ENTRY, TODAY).expect_err("conflict");
    assert!(
        combined.to_string().starts_with(
            "POLICY_EXCEPTION_PARSE_ERROR: exceptions file with the new entry appended is invalid: "
        ),
        "{combined}"
    );
}
