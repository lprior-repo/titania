use proptest::prelude::*;
use titania_policy::{
    ExceptionDraft, build_exception_toml, parse_exceptions, prune_expired_exceptions,
};

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn prune_partitions_expired_and_active_entries_and_output_always_parses(
        active_days in 0_u32..200_u32,
        owner in "[a-zA-Z0-9._-]{1,15}",
    ) {
        let today = "2026-06-15";
        let active_toml = build_exception_toml(
            &ExceptionDraft {
                rule_id: "BYPASS_ALLOW_ATTR",
                path: "src/lib.rs",
                owner: &owner,
                reason: "active window",
                review: "PR-10",
                days: active_days,
            },
            today,
        )
        .expect("active");
        let expired_toml = format!(
            "[[exceptions]]\nrule_id = \"BYPASS_UNSAFE_CODE\"\npath = \"src/old.rs\"\nowner = \"{owner}\"\nreason = \"old\"\nreview = \"PR-1\"\nexpires_on = \"2020-01-01\"\n"
        );
        let combined = format!("{active_toml}\n{expired_toml}");
        let report = prune_expired_exceptions(&combined, today).expect("prune");
        prop_assert_eq!(report.kept_count, 1);
        prop_assert_eq!(report.removed_count, 1);
        prop_assert_eq!(report.removed[0].rule_id.as_str(), "BYPASS_UNSAFE_CODE");

        let reparsed = parse_exceptions(&report.rendered_toml, today).expect("valid after prune");
        prop_assert_eq!(reparsed.len(), 1);
        prop_assert_eq!(reparsed[0].rule_id.as_str(), "BYPASS_ALLOW_ATTR");
    }
}

#[test]
fn prune_handles_empty_and_all_expired_files() {
    let empty = prune_expired_exceptions("", "2026-06-15").expect("empty");
    assert_eq!(empty.kept_count, 0);
    assert_eq!(empty.removed_count, 0);
    assert!(empty.rendered_toml.is_empty());

    let only_expired = "[[exceptions]]\nrule_id = \"BYPASS_ALLOW_ATTR\"\npath = \"src/lib.rs\"\nowner = \"a\"\nreason = \"r\"\nreview = \"PR-1\"\nexpires_on = \"2021-01-01\"\n";
    let res = prune_expired_exceptions(only_expired, "2026-06-15").expect("expired");
    assert_eq!(res.kept_count, 0);
    assert_eq!(res.removed_count, 1);
    assert!(res.rendered_toml.is_empty());
}
