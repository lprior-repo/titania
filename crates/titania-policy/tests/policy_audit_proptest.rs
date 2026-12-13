use proptest::prelude::*;
use titania_policy::{
    PolicyAuditError, PolicyAuditInputs, PolicyDefaults, audit_policy_files,
    days_between_iso_dates, days_from_civil,
};

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn days_between_is_antisymmetric_and_zero_on_equal_dates(
        y1 in 2000_i64..2099_i64,
        m1 in 1_u32..=12_u32,
        d1 in 1_u32..=28_u32,
        y2 in 2000_i64..2099_i64,
        m2 in 1_u32..=12_u32,
        d2 in 1_u32..=28_u32,
    ) {
        let a = format!("{y1:04}-{m1:02}-{d1:02}");
        let b = format!("{y2:04}-{m2:02}-{d2:02}");
        let ab = days_between_iso_dates(&a, &b).expect("ab");
        let ba = days_between_iso_dates(&b, &a).expect("ba");
        prop_assert_eq!(ab, -ba);
        prop_assert_eq!(days_between_iso_dates(&a, &a), Some(0));
    }

    #[test]
    fn audit_flags_only_exceptions_within_warn_window(
        warn_days in 0_u32..30_u32,
        offset in 0_u32..25_u32,
    ) {
        let today = "2026-06-01";
        let day = 1 + offset;
        let expires = format!("2026-06-{day:02}");
        let exceptions = format!(
            "[[exceptions]]\nrule_id = \"BYPASS_ALLOW_ATTR\"\npath = \"src/lib.rs\"\nowner = \"alice\"\nreason = \"migration\"\nreview = \"PR-42\"\nexpires_on = \"{expires}\"\n"
        );
        let report = audit_policy_files(
            &PolicyDefaults::embedded(),
            PolicyAuditInputs { exceptions: Some(&exceptions), ..PolicyAuditInputs::default() },
            today,
            warn_days,
        )
        .expect("audit");

        prop_assert_eq!(report.active_exception_count, 1);
        prop_assert_eq!(report.policy_digest.len(), 64);
        if offset <= warn_days {
            prop_assert_eq!(report.expiring_soon.len(), 1);
            prop_assert_eq!(report.expiring_soon[0].days_remaining, offset);
        } else {
            prop_assert!(report.expiring_soon.is_empty());
        }
    }
}

#[test]
fn days_from_civil_known_epoch_and_leap_day() {
    assert_eq!(days_from_civil(1970, 1, 1), Some(0));
    assert_eq!(days_from_civil(2024, 2, 29), Some(19_782));
    assert_eq!(days_from_civil(2025, 2, 29), None);
    assert_eq!(days_from_civil(0, 1, 1), None);
}

#[test]
fn audit_rejects_expired_exception() {
    let exceptions = "[[exceptions]]\nrule_id = \"BYPASS_ALLOW_ATTR\"\npath = \"src/lib.rs\"\nowner = \"alice\"\nreason = \"old\"\nreview = \"PR-1\"\nexpires_on = \"2025-12-31\"\n";
    let err = audit_policy_files(
        &PolicyDefaults::embedded(),
        PolicyAuditInputs { exceptions: Some(exceptions), ..PolicyAuditInputs::default() },
        "2026-01-01",
        14,
    )
    .expect_err("expired must fail");
    assert!(matches!(err, PolicyAuditError::Exceptions(_)));
}
