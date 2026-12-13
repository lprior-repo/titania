use proptest::prelude::*;
use titania_policy::{ExceptionError, PolicyDefaults, PolicyDigest, parse_exceptions};

fn digest_of(toml: &str) -> PolicyDigest {
    let defaults = PolicyDefaults::embedded();
    PolicyDigest::compute(&defaults, Some(toml), None, None, None)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn digest_is_invariant_to_key_order_and_comments(
        k1 in "[a-z][a-z0-9_]{1,8}",
        k2 in "[a-z][a-z0-9_]{1,8}",
        v1 in "[a-zA-Z0-9_-]{1,12}",
        v2 in 0_i64..1000_i64,
    ) {
        prop_assume!(k1 != k2);
        let doc_a = format!("# comment\n{k1} = \"{v1}\"\n{k2} = {v2}\n");
        let doc_b = format!("{k2} = {v2}\n\n{k1} = \"{v1}\" # trailing\n");
        prop_assert_eq!(digest_of(&doc_a), digest_of(&doc_b));
    }

    #[test]
    fn digest_distinguishes_datetime_from_table_and_string(
        year in 2000_u32..2099_u32,
        month in 1_u32..=12_u32,
        day in 1_u32..=28_u32,
    ) {
        let iso = format!("{year:04}-{month:02}-{day:02}");
        let dt = format!("d = {iso}\n");
        let st = format!("d = \"{iso}\"\n");
        let tb = format!("[d]\nv = \"{iso}\"\n");
        let d_dt = digest_of(&dt);
        let d_st = digest_of(&st);
        let d_tb = digest_of(&tb);
        prop_assert_ne!(d_dt.clone(), d_st);
        prop_assert_ne!(d_dt, d_tb);
    }
}

#[test]
fn digest_changes_when_raw_malformed_toml_changes() {
    let defaults = PolicyDefaults::embedded();
    let empty = PolicyDigest::compute(&defaults, None, None, None, None);
    let bad_a = digest_of("not = [valid");
    let bad_b = digest_of("not = [valid_other");
    assert_ne!(bad_a, empty);
    assert_ne!(bad_a, bad_b);
}

#[test]
fn exceptions_reject_year_zero() {
    let toml = "[[exceptions]]\nrule_id = \"BYPASS_CARGO_CONFIG_FLAGS\"\npath = \".cargo/config.toml\"\nreason = \"test\"\nowner = \"alice\"\nreview = \"PR-1\"\nexpires_on = \"0000-01-01\"\n";
    let err = parse_exceptions(toml, "2026-01-01").expect_err("year zero must fail");
    assert!(matches!(err, ExceptionError::InvalidField { field, .. } if field == "expires_on"));
}
