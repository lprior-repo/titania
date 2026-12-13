use proptest::prelude::*;
use titania_policy::{
    ExceptionDraft, PolicyAuditInputs, PolicyDefaults, add_days_iso, audit_policy_files,
    build_exception_toml, civil_from_days, days_between_iso_dates, days_from_civil,
    parse_exceptions,
};

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn civil_and_days_round_trip_across_centuries(
        year in 1970_i64..2400_i64,
        month in 1_u32..=12_u32,
        day in 1_u32..=28_u32,
    ) {
        let days = days_from_civil(year, month, day).expect("valid date");
        let back = civil_from_days(days).expect("valid days");
        prop_assert_eq!(back, (year, month, day));
    }

    #[test]
    fn add_days_iso_advances_exact_day_count(
        year in 2020_i64..2050_i64,
        month in 1_u32..=12_u32,
        day in 1_u32..=28_u32,
        offset in 0_u32..1000_u32,
    ) {
        let start = format!("{year:04}-{month:02}-{day:02}");
        let end = add_days_iso(&start, offset).expect("add days");
        let delta = days_between_iso_dates(&start, &end).expect("delta");
        prop_assert_eq!(delta, i64::from(offset));
    }

    #[test]
    fn scaffolded_exception_always_parses_and_audits_cleanly(
        owner in "[a-zA-Z0-9._-]{1,20}",
        reason in "[a-zA-Z0-9][a-zA-Z0-9 .,;:'\"-]{0,39}",
        review in "PR-[0-9]{1,5}",
        days in 0_u32..365_u32,
    ) {
        let today = "2026-06-15";
        let draft = ExceptionDraft {
            rule_id: "BYPASS_ALLOW_ATTR",
            path: "src/lib.rs",
            owner: &owner,
            reason: &reason,
            review: &review,
            days,
        };
        let toml = build_exception_toml(&draft, today).expect("build toml");
        let parsed = parse_exceptions(&toml, today).expect("parse generated toml");
        prop_assert_eq!(parsed.len(), 1);
        prop_assert_eq!(parsed[0].rule_id.as_str(), "BYPASS_ALLOW_ATTR");

        let audit = audit_policy_files(
            &PolicyDefaults::embedded(),
            PolicyAuditInputs { exceptions: Some(&toml), ..PolicyAuditInputs::default() },
            today,
            30,
        )
        .expect("audit");
        prop_assert_eq!(audit.active_exception_count, 1);
        prop_assert_eq!(audit.expiring_soon.len(), usize::from(days <= 30));
    }
}

#[test]
fn scaffold_rejects_invalid_rule_path_and_empty_fields() {
    let base = ExceptionDraft {
        rule_id: "BYPASS_ALLOW_ATTR",
        path: "src/lib.rs",
        owner: "alice",
        reason: "legacy",
        review: "PR-1",
        days: 14,
    };
    assert!(
        build_exception_toml(&ExceptionDraft { rule_id: "lowercase", ..base }, "2026-06-15")
            .is_err()
    );
    assert!(
        build_exception_toml(&ExceptionDraft { path: "/abs/path.rs", ..base }, "2026-06-15")
            .is_err()
    );
    assert!(build_exception_toml(&ExceptionDraft { owner: "   ", ..base }, "2026-06-15").is_err());
}
